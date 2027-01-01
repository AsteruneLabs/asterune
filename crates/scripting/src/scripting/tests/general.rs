use super::SeenObjects;
use glam::{EulerRot, Vec3};

use crate::WorldRef;
use crate::gui::{GradientStyle, StrokeAlign};
use crate::input::InputEvent;
use crate::instance::object::Shape;
use crate::instance::{ClassId, ComponentClass, InstanceArena, InstanceComponent};
use crate::reflection::Variant;
use crate::scripting::ScriptLogLevel;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::tests::{floored_host, host, run_checked, run_internal_checked};
use crate::session::{CoreActionRequest, CoreSettingValue};
use crate::world::ControlIntent;
use crate::world::World;
use crate::{enums, gui, place, serialize};

#[test]
fn touched_fires_once_per_touching_part() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
            local pad = Object.block()
            pad.Name = "Pad"
            pad.Position = Vector3.new(0, 2, 0)
            pad:GetComponent(Geometry).Size = Vector3.new(8, 4, 8)
            pad:RemoveComponent(RigidBody)
            pad.Parent = world
            _G.hits = 0
            pad.Touched:Connect(function()
                _G.hits = _G.hits + 1
            end)
            "#,
        "touch-count",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    for _ in 0..30 {
        world.borrow_mut().step(1.0 / 240.0);
        host.dispatch_touches();
    }
    run_checked(
        &host,
        "_G.first = _G.hits assert(_G.hits > 0, 'the body touched the pad')",
        "touch-count-check",
    );
    for _ in 0..30 {
        world.borrow_mut().step(1.0 / 240.0);
        host.dispatch_touches();
    }
    run_checked(
        &host,
        r#"assert(_G.hits == _G.first, "Touched fired again for limbs still touching: " .. _G.hits .. " after " .. _G.first)"#,
        "touch-count-steady",
    );
}

#[test]
fn touch_events_fire_for_both_parts() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            first = Object.block({ Parent = world })
            first.Name = "First"
            first:RemoveComponent(RigidBody)
            first.Position = Vector3.new(0, 5, 0)
            first:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            second = Object.block({ Parent = world })
            second.Name = "Second"
            if not second:HasComponent(RigidBody) then second:AddComponent(RigidBody) end
            second.Position = Vector3.new(0, 7, 0)
            second:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            began, ended = 0, 0
            first.Touched:Connect(function(hit)
                assert(hit.Name == "Second")
                began = began + 1
            end)
            first.TouchEnded:Connect(function(hit)
                assert(hit.Name == "Second")
                ended = ended + 1
            end)
            "#,
        "part-touch",
    );
    for _ in 0..120 {
        world.borrow_mut().step(1.0 / 240.0);
    }
    host.dispatch_touches();
    run_checked(
        &host,
        "assert(began == 1 and ended == 0)",
        "part-touch-check",
    );
    let second = world
        .borrow()
        .seen()
        .find(|part| part.name == "Second")
        .unwrap()
        .id;
    {
        let mut at = world.borrow_mut().world_pose(second).unwrap();
        at.position = Vec3::X * 20.0;
        world
            .borrow_mut()
            .set_object_world_frame(second, "Transform", at)
            .unwrap();
    }
    world.borrow_mut().step(1.0 / 240.0);
    host.dispatch_touches();
    run_checked(
        &host,
        "assert(began == 1 and ended == 1)",
        "part-touch-end-check",
    );
}

#[test]
fn enums_and_part_defaults() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            assert(Enum.Material.Glow.Value == 2)
            assert(tostring(Enum.Material.Plastic) == "Enum.Material.Plastic")
            local part = Object.block({ Parent = world })
            assert(part.ClassName == "Object")
            assert(part:IsA("Object") and part:IsA("Instance"))
            part:GetComponent(Renderable).Material = Enum.Material.Glow
            assert(part:GetComponent(Renderable).Material == Enum.Material.Glow)
            local body, collider = part:GetComponent(RigidBody), part:GetComponent(Collider)
            assert(body.Mass > 0)
            assert(collider.CustomPhysicalProperties == nil)
            local physical = PhysicalProperties.new(2000, 0.8, 0.25, 3, 4)
            assert(physical.Density == 2000 and physical.FrictionWeight == 3)
            collider.CustomPhysicalProperties = physical
            assert(collider.CustomPhysicalProperties == physical)
            assert(math.abs(collider.Friction - 0.8) < 0.0001 and collider.Elasticity == 0.25)
            assert(math.abs(body.Mass - 2000) < 0.01, body.Mass)
            collider.Friction = 8
            collider.Elasticity = -1
            assert(collider.Friction == 2 and collider.Elasticity == 0)
            collider.CustomPhysicalProperties = nil
            assert(part:GetComponent(Collider).CustomPhysicalProperties == nil)
            local ice = PhysicalProperties.new(Enum.Material.Ice)
            assert(math.abs(ice.Friction - 0.02) < 0.0001)
            assert(not pcall(function() return part.BrickColor end))
            local red = Color.fromRGB(255, 0, 0)
            part:GetComponent(Renderable).Color = red
            assert(math.abs(part:GetComponent(Renderable).Color.R - red.R) < 0.001
                and math.abs(part:GetComponent(Renderable).Color.G - red.G) < 0.001
                and math.abs(part:GetComponent(Renderable).Color.B - red.B) < 0.001,
                "a colour is set through Color")
            "#,
        "test",
    );
    let world = world.borrow();
    let part = world.seen().next().unwrap();
    assert_eq!(enums::material_name(part.material), "Glow");
}

#[test]
fn gui_value_types_and_enums() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local v = Vector2.new(3, 4)
            assert(v.X == 3 and v.Y == 4 and v.Magnitude == 5)
            assert(v:Dot(Vector2.new(2, 1)) == 10)
            assert(v + Vector2.new(1, 2) == Vector2.new(4, 6))
            local u = UDim.new(0.5, 12)
            assert(u.Scale == 0.5 and u.Offset == 12)
            local size = UDim2.new(1, -20, 0, 48)
            assert(size.X.Scale == 1 and size.X.Offset == -20)
            assert(size.Y.Scale == 0 and size.Y.Offset == 48)
            assert(UDim2.fromScale(0.5, 1).Y.Scale == 1)
            assert(UDim2.fromOffset(10, 20).X.Offset == 10)
            local enumTypes = Enum:GetEnums()
            assert(#enumTypes >= 4)
            local materials = Enum.Material:GetEnumItems()
            assert(materials[1] == Enum.Material.Plastic)
            assert(tostring(Enum.Material) == "Material")
            "#,
        "value-types",
    );
}

#[test]
fn core_classes_api() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            assert(Enum.LevelOfDetailSetting.High.Value == 2)

            local range = NumberRange.new(2, 4)
            assert(range.Min == 2 and range.Max == 4)
            local seq = NumberSequence.new({
                NumberSequenceKeypoint.new(0, 1),
                NumberSequenceKeypoint.new(1, 3),
            })
            assert(seq:Evaluate(0.5) == 2)
            local colorSeq = ColorSequence.new(Color.new(1, 0, 0), Color.new(0, 0, 1))
            local midColor = colorSeq:Evaluate(0.5)
            assert(math.abs(midColor.R - 0.5) < 0.001 and math.abs(midColor.B - 0.5) < 0.001)


            local part = Object.block({ Parent = world })
            local geometry, look = part:GetComponent(Geometry), part:GetComponent(Renderable)
            geometry.Asset = "astassetid://123"
            geometry.MeshScale = Vector3.new(2, 3, 4)
            geometry.MeshOffset = Vector3.new(0.28, 0.56, 0.84)
            look.TextureId = "astassetid://456"
            look.VertexColor = Color.new(0.5, 0.75, 1)
            assert(geometry.Asset == "astassetid://123", "a mesh by asset")
            assert(geometry.MeshScale.X == 2, "its scale")
            assert(look.TextureId == "astassetid://456", "its picture")

            local emitter = Instance.new("ParticleEmitter", part)
            emitter.Texture = "astassetid://particle"
            emitter.LightEmission = 0.5
            emitter.SpeedRange = NumberRange.new(4, 8)
            emitter.ColorSequence = ColorSequence.new(Color.new(1, 0, 0), Color.new(0, 1, 0))
            emitter.TransparencySequence = NumberSequence.new(0.25)
            emitter.SizeSequence = NumberSequence.new(2)
            emitter.Acceleration = Vector3.new(0, 1.4, 0)
            emitter.EmissionDirection = Enum.NormalId.Top
            emitter.LockedToObject = true
            assert(emitter.SpeedRange.Min == 4 and emitter.LockedToObject == true)
            assert(emitter.ColorSequence:Evaluate(1).G == 1)


            local box = part:AddComponent(Highlight)
            box.FillTransparency = 0.25
            box.LineThickness = 0.056
            assert(box.Object == part and box.FillTransparency == 0.25)

            local sliced = Instance.new("ImageLabel")
            sliced.ScaleType = Enum.ScaleType.Slice
            sliced.SliceCenter = Rect.new(8, 8, 24, 24)
            assert(sliced.SliceCenter == Rect.new(8, 8, 24, 24))
            sliced.SliceCenter = {8, 8, 8, 8}
            assert(sliced.SliceCenter.Min.X == 8 and sliced.SliceCenter.Max.Y == 8)

            local complete = Object.block({ Parent = world })
            complete.Name = "core-classes-complete"
            "#,
        "core-classes",
    );

    let world = world.borrow();
    assert!(
        world
            .seen()
            .any(|part| part.name == "core-classes-complete")
    );
}

#[test]
fn lighting_is_shared_world_state() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local Lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
            Lighting.Brightness = 2
            Lighting.Ambient = Color.new(0.1, 0.2, 0.3)
            Lighting.OutdoorAmbient = Color.new(0.4, 0.5, 0.6)
            Lighting.FogColor = Color.fromRGB(20, 40, 60)
            Lighting.FogStart = 25
            Lighting.FogEnd = 400
            Lighting.ClockTime = 18.5
            Lighting.GeographicLatitude = 35
            assert(Lighting.GlobalShadows == false)
            Lighting.GlobalShadows = true
            assert(Lighting.Style == Enum.LightingStyle.Classic)
            Lighting.Style = Enum.LightingStyle.Realistic
            Lighting.ShadowSoftness = 0.25
            Lighting.EnvironmentDiffuseScale = 0.75
            Lighting.EnvironmentSpecularScale = 0.9
            Lighting.PrioritizeLightingQuality = true
            Lighting.ColorShift_Top = Color.new(0.2, 0.1, 0)
            Lighting.ExposureCompensation = 0.5
            assert(math.abs(Lighting.ClockTime - 18.5) < 0.001)
            "#,
        "lighting",
    );
    let lighting = world.borrow().lighting;
    assert_eq!(lighting.brightness, 2.0);
    assert_eq!(lighting.fog_start, 25.0);
    assert_eq!(lighting.fog_end, 400.0);
    assert_eq!(lighting.clock_time, 18.5);
    assert!(lighting.global_shadows);
    assert!(lighting.is_realistic());
    assert_eq!(lighting.shadow_softness, 0.25);
    assert_eq!(lighting.environment_diffuse_scale, 0.75);
    assert_eq!(lighting.environment_specular_scale, 0.9);
    assert!(lighting.prioritize_lighting_quality);
    assert_eq!(lighting.color_shift_top, [0.2, 0.1, 0.0]);
    assert_eq!(lighting.exposure_compensation, 0.5);
}

#[test]
fn sample_water_resolves_containing_pool() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local pool = Object.waterVolume()
        pool.Position = Vector3.new(0, 3, 0)
        pool:GetComponent(Collider).Size = Vector3.new(8, 4, 8)
        pool.Parent = world
        local found = world:SampleWater(Vector3.new(1, 4, 1))
        assert(found and found.Object == pool, "the pool it is in")
        assert(math.abs(found.Height - 5) < 0.01 and math.abs(found.Depth - 4) < 0.01,
            found.Height .. " " .. found.Depth)
        assert(found.Velocity == Vector3.zero, "still water")
        assert(world:SampleWater(Vector3.new(1, 6, 1)) == nil, "over it")
        assert(world:SampleWater(Vector3.new(1, 6, 1), 1.5) ~= nil, "looked for from higher up")
        assert(world:SampleWater(Vector3.new(9, 4, 1)) == nil, "beside it")
        "#,
        "sample water",
    );
}

#[test]
fn wait_resumes_via_scheduler() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part.Name = "Waiter"
            task.wait(0.5)
            part.Name = "Done"
            "#,
        "test",
    );
    assert!(world.borrow().seen().any(|p| p.name == "Waiter"));
    for _ in 0..20 {
        host.step(1.0 / 60.0);
    }
    assert!(world.borrow().seen().any(|p| p.name == "Waiter"));
    for _ in 0..15 {
        host.step(1.0 / 60.0);
    }
    assert!(world.borrow().seen().any(|p| p.name == "Done"));
}

#[test]
fn players_service_fires_added_and_removing() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local Players = game:GetService("Players")
            local joins = Object.block({ Parent = world })
            joins.Name = "none"
            Players.PlayerAdded:Connect(function(player)
                joins.Name = "joined:" .. player.Name .. ":" .. tostring(player.UserId)
            end)
            Players.PlayerRemoving:Connect(function(player)
                joins.Name = "left:" .. player.Name
            end)
            "#,
        "test",
    );
    world
        .borrow_mut()
        .add_player_with_body(42, "builderman", Vec3::ZERO);
    host.fire_player_added(42);
    assert!(
        world
            .borrow()
            .seen()
            .any(|p| p.name == "joined:builderman:42")
    );
    host.fire_player_removing(42);
    world.borrow_mut().remove_player(42);
    assert!(world.borrow().seen().any(|p| p.name == "left:builderman"));
}

#[test]
fn starter_gui_core_action_requests() {
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    let client_host = ScriptHost::new_client(world.clone(), "Core action test").unwrap();
    client_host
        .run(
            r#"
            local starter = game:GetService("UI")
            starter:RequestCoreAction("LeaveGame")
            starter:RequestCoreAction("Rejoin")
            local ok = pcall(function()
                starter:RequestCoreAction("DeleteEverything")
            end)
            assert(not ok, "unknown shell actions must be rejected")
            "#,
            "core-action-request-test",
        )
        .unwrap();
    assert_eq!(
        world.borrow_mut().take_core_actions(),
        vec![CoreActionRequest::LeaveGame, CoreActionRequest::Rejoin,]
    );

    let (server_world, server_host) = host();
    server_host
        .run(
            r#"
                local ok = pcall(function()
                    game:GetService("UI"):RequestCoreAction("LeaveGame")
                end)
                assert(not ok, "dedicated-server scripts cannot request client shell actions")
                "#,
            "server-core-action-rejection-test",
        )
        .unwrap();
    assert!(server_world.borrow_mut().take_core_actions().is_empty());
}

#[test]
fn starter_gui_setting_requests() {
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    let client_host = ScriptHost::new_client(world.clone(), "Core setting test").unwrap();
    client_host
        .run_internal(
            r#"
            local starter = game:GetService("UI")
            starter:SetCoreSetting("quality", "ultra")
            starter:SetCoreSetting("volume", 0.5)
            starter:SetCoreSetting("volume", 0.75)
            starter:SetCoreSetting("vsync", false)
            for _, bad in { {}, nil, function() end } do
                local ok = pcall(function()
                    starter:SetCoreSetting("volume", bad)
                end)
                assert(not ok, "a setting must be a boolean, number or string")
            end
            local ok = pcall(function()
                starter:SetCoreSetting("  ", true)
            end)
            assert(not ok, "a setting must be named")
            "#,
            "core-setting-request-test",
        )
        .unwrap();
    let requests = world.borrow_mut().take_core_settings();
    assert_eq!(
        requests
            .iter()
            .map(|request| (request.name.as_str(), request.value.clone()))
            .collect::<Vec<_>>(),
        vec![
            ("quality", CoreSettingValue::Text("ultra".into())),
            ("volume", CoreSettingValue::Number(0.75)),
            ("vsync", CoreSettingValue::Bool(false)),
        ]
    );

    client_host
        .run(
            r#"
                local ok = pcall(function()
                    game:GetService("UI"):SetCoreSetting("quality", "low")
                end)
                assert(not ok, "a place cannot write the player's own settings")
                "#,
            "place-core-setting-rejection-test",
        )
        .unwrap();
    let (server_world, server_host) = host();
    server_host
        .run(
            r#"
                local ok = pcall(function()
                    game:GetService("UI"):SetCoreSetting("quality", "low")
                end)
                assert(not ok, "a place cannot write the player's own settings")
                "#,
            "server-core-setting-rejection-test",
        )
        .unwrap();
    assert!(world.borrow_mut().take_core_settings().is_empty());
    assert!(server_world.borrow_mut().take_core_settings().is_empty());
}

#[test]
fn core_scripts_run_offline() {
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Server,
    ));
    let host = ScriptHost::new_client(world.clone(), "Offline shell test").unwrap();
    host.set_local_player_id(1);
    host.run_internal(
        r#"
            local starter = game:GetService("UI")
            starter:SetCoreSetting("quality", "ultra")
            starter:RequestCoreAction("Rejoin")
            starter:SendCoreChatMessage("hello")
            "#,
        "offline-core-shell-test",
    )
    .unwrap();
    assert_eq!(host.drain_core_chat_requests(), vec!["hello".to_owned()]);
    assert_eq!(
        world
            .borrow_mut()
            .take_core_settings()
            .iter()
            .map(|request| request.name.as_str())
            .collect::<Vec<_>>(),
        vec!["quality"]
    );
    assert_eq!(
        world.borrow_mut().take_core_actions(),
        vec![CoreActionRequest::Rejoin]
    );
}

#[test]
fn starter_gui_chat_requests() {
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    let client_host = ScriptHost::new_client(world.clone(), "Core chat test").unwrap();
    client_host
        .run(
            r#"
                local starter = game:GetService("UI")
                starter:SendCoreChatMessage("  hello world  ")
                starter:SendCoreChatMessage("   ")
                starter:SendCoreChatMessage(string.rep("x", 240))
                "#,
            "core-chat-request-test",
        )
        .unwrap();
    let queued = client_host.drain_core_chat_requests();
    assert_eq!(queued[0], "hello world");
    assert_eq!(queued[1].chars().count(), 200);
    assert_eq!(queued.len(), 2);

    let (_server_world, server_host) = host();
    server_host
        .run(
            r#"
                local ok = pcall(function()
                    game:GetService("UI"):SendCoreChatMessage("hello")
                end)
                assert(not ok)
                "#,
            "server-core-chat-rejection-test",
        )
        .unwrap();
    assert!(server_host.drain_core_chat_requests().is_empty());
}

#[test]
fn move_publishes_control_intent() {
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    world
        .borrow_mut()
        .add_player_with_body(7, "Controller", Vec3::ZERO);
    let client = ScriptHost::new_client(world.clone(), "Control intent test").unwrap();
    client
        .run(
            r#"
                local player = game:GetService("Players").LocalPlayer
                player:Move(Vector3.new(4, 9, -3), true)
                "#,
            "control-intent-test",
        )
        .unwrap();

    let intent = client.control_intent();
    assert!((intent.direction - Vec3::new(0.8, 0.0, -0.6)).length() < 1e-5);
    assert!(intent.camera_relative);

    client.clear_control_intent();
    assert_eq!(client.control_intent(), ControlIntent::default());
}

#[test]
fn common_services_have_stable_identity() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local names = {
                "World", "Players", "Time",
                "Shared", "Client", "Server",
                "UI", "Tweens", "Tags",
                "Physics", "Audio", "Input",
            }
            for _, name in ipairs(names) do
                local service = game:GetService(name)
                assert(service ~= nil)
                assert(service.ClassName == name or name == "World")
                assert(game:FindService(name) == service)
                assert(game[name] == service)
            end
            assert(game:FindService("NotAService") == nil)
            "#,
        "services-test",
    );
}

#[test]
fn load_animation_returns_track() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        r#"
            local player = game:GetService("Players"):GetPlayers()[1]
            local animator = player.Controlled:GetComponent(Animator)
            local animation = Instance.new("Animation")
            animation.AnimationId = "astassetid://123"
            local track = animator:LoadAnimation(animation)
            assert(track.Animation == animation)
            track:Play(0, 1, 1.5)
            assert(track.IsPlaying)
            assert(track.Speed == 1.5)
            track:Stop()
            assert(not track.IsPlaying)
            "#,
        "character-animation-track-test",
    );
}

#[test]
fn animation_track_samples_and_fires_markers() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        r#"
            local provider = game:GetService("Animations")
            local player = game:GetService("Players"):GetPlayers()[1]
            local character = player.Controlled:GetComponent(Animator)

            local sequence = Instance.new("KeyframeSequence")
            sequence.Loop = false

            local start = Instance.new("Keyframe")
            start.Name = "Start"
            start.Time = 0
            local torso0 = Instance.new("Pose")
            torso0.Name = "Torso"
            local arm0 = Instance.new("Pose")
            arm0.Name = "Right Arm"
            arm0.Transform = Transform.new()
            torso0:AddSubPose(arm0)
            start:AddPose(torso0)
            sequence:AddKeyframe(start)

            local reach = Instance.new("Keyframe")
            reach.Name = "Reach"
            reach.Time = 1
            local torso1 = Instance.new("Pose")
            torso1.Name = "Torso"
            local arm1 = Instance.new("Pose")
            arm1.Name = "Right Arm"
            arm1.Transform = Transform.Angles(math.pi / 2, 0, 0)
            torso1:AddSubPose(arm1)
            reach:AddPose(torso1)
            sequence:AddKeyframe(reach)

            local animation = Instance.new("Animation")
            animation.AnimationId = provider:Register(sequence)
            local track = character:LoadAnimation(animation)
            assert(track.Length == 1)
            assert(track.Looped == false)
            track.KeyframeReached:Connect(function(name)
                if name == "Reach" then
                    local marker = Object.block({ Parent = world })
                    marker.Name = "animation-keyframe-marker"
                end
            end)
            track.Stopped:Connect(function()
                local marker = Object.block({ Parent = world })
                marker.Name = "animation-stopped-marker"
            end)
            track:Play(0, 1, 1)
            "#,
        "si-d08-animation-track-regression",
    );

    host.step(0.5);
    let half_turn = {
        let world = world.borrow();
        let model = world.player_body(7).unwrap();
        let joint_id = world
            .instances()
            .find_first_child(model, "Right Shoulder", true)
            .unwrap();
        let joint = world.node(joint_id).unwrap();
        let InstanceComponent::Joint(joint) = &joint.component else {
            panic!("Right Shoulder should be a Motor6D");
        };
        joint.transform_rotation.to_euler(EulerRot::XYZ).0
    };
    assert!(
        (half_turn - std::f32::consts::FRAC_PI_4).abs() < 0.08,
        "halfway through the sequence should rotate the shoulder about 45 degrees, got {half_turn}"
    );

    host.step(0.6);
    let world = world.borrow();
    assert!(
        world
            .seen()
            .any(|part| part.name == "animation-keyframe-marker"),
        "KeyframeReached should fire for the crossed final keyframe"
    );
    assert!(
        world
            .seen()
            .any(|part| part.name == "animation-stopped-marker"),
        "non-looped AnimationTrack should auto-stop at the sequence length"
    );
}

#[test]
fn keyframe_priority_values() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local sequence = Instance.new("KeyframeSequence", world)
            assert(sequence.Loop == true)
            assert(sequence.Priority == Enum.AnimationPriority.Action)
            sequence.Loop = false
            sequence.Priority = Enum.AnimationPriority.Core

            local keyframe = Instance.new("Keyframe")
            keyframe.Time = 1.25
            sequence:AddKeyframe(keyframe)
            assert(#sequence:GetKeyframes() == 1)
            assert(sequence:GetKeyframes()[1].Time == 1.25)
            "#,
        "keyframe-sequence-priority",
    );

    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let sequence = loaded
        .iter()
        .find(|node| node.class == ClassId::KeyframeSequence)
        .expect("KeyframeSequence should survive place round trip");
    let InstanceComponent::KeyframeSequence(sequence) = &sequence.component else {
        panic!("KeyframeSequence component should survive place round trip");
    };
    assert!(!sequence.looped);
    assert_eq!(sequence.priority, 1000);
    let keyframe = loaded
        .iter()
        .find(|node| node.class == ClassId::Keyframe)
        .expect("Keyframe should survive place round trip");
    let InstanceComponent::Keyframe(keyframe) = &keyframe.component else {
        panic!("Keyframe component should survive place round trip");
    };
    assert!((keyframe.time - 1.25).abs() < 0.001);
}

#[test]
fn heartbeat_moves_scripted_parts() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local Time = game:GetService("Time")
            local platform = Object.block({ Parent = world })
            platform.Name = "Platform"
            platform:RemoveComponent(RigidBody)
            local t = 0
            Time.Update:Connect(function(dt)
                t += dt
                platform.Position = Vector3.new(t * 10, 8, 0)
            end)
            "#,
        "test",
    );
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    let world = world.borrow();
    let part = world.seen().find(|p| p.name == "Platform").unwrap();
    assert!((part.position.x - 5.0).abs() < 0.2);
}

#[test]
fn transform_and_shape_reach_world() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part.Name = "Cylinder"
            part.Transform = Transform.new(10, 8, 30) * Transform.Angles(0, math.pi / 2, 0)
            part:GetComponent(Geometry).Shape = Enum.Shape.Cylinder
            part:GetComponent(RigidBody).AngularVelocity = Vector3.new(0, 2, 0)
            "#,
        "test",
    );

    let world = world.borrow();
    let part = world.seen().find(|part| part.name == "Cylinder").unwrap();
    assert_eq!(part.position, Vec3::new(10.0, 8.0, 30.0));
    assert_eq!(part.shape, Shape::Cylinder);
    assert_eq!(part.angular_velocity, Vec3::new(0.0, 2.0, 0.0));
    assert!((part.rotation * -Vec3::Z - -Vec3::X).length() < 1e-5);
}

#[test]
fn wedge_is_part_with_shape() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local wedge = Object.block({ Parent = world })
            wedge:GetComponent(Geometry).Shape = Enum.Shape.Wedge
            wedge.Name = "Ramp"
            wedge:GetComponent(Geometry).Size = Vector3.new(4, 2, 6)
            assert(wedge:GetComponent(Geometry).Shape == Enum.Shape.Wedge)

            local corner = Object.block({ Parent = world })
            corner:GetComponent(Geometry).Shape = Enum.Shape.CornerWedge
            corner.Name = "CornerWedge"
            assert(corner:GetComponent(Geometry).Shape == Enum.Shape.CornerWedge)

            corner:GetComponent(Geometry).Shape = Enum.Shape.Truss
            assert(corner:GetComponent(Geometry).Shape == Enum.Shape.Truss)
            corner:GetComponent(Geometry).Shape = Enum.Shape.CornerWedge
            "#,
        "wedge-shapes",
    );
    let world = world.borrow();
    let wedge = world.seen().find(|part| part.name == "Ramp").unwrap();
    assert_eq!(wedge.shape, Shape::Wedge);
    assert_eq!(wedge.size, Vec3::new(4.0, 2.0, 6.0));
    let corner = world
        .seen()
        .find(|part| part.name == "CornerWedge")
        .unwrap();
    assert_eq!(corner.shape, Shape::CornerWedge);
}

#[test]
fn transform_composition_rotates_local_translation() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part.Name = "Composed"
            part.Transform = Transform.Angles(0, math.pi / 2, 0) * Transform.new(0, 0, -5)
            "#,
        "test",
    );

    let world = world.borrow();
    let part = world.seen().find(|part| part.name == "Composed").unwrap();
    assert!((part.position - Vec3::new(-5.0, 0.0, 0.0)).length() < 1e-5);
}

#[test]
fn transform_constructors_and_transforms() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local quaternion = Transform.new(1, 2, 3, 0, math.sin(math.pi / 4), 0, math.cos(math.pi / 4))
            local x, y, z = quaternion:GetComponents()
            local first, second = quaternion:PointToWorldSpace(
                Vector3.new(0, 0, -2),
                Vector3.new(0, 1, 0)
            )

            local result = Object.block({ Parent = world })
            result.Name = "TransformResult"
            result.Transform = Transform.fromAxisAngle(Vector3.new(0, 1, 0), math.pi / 2) + Vector3.new(x, y, z)
            result:GetComponent(Geometry).Size = second - first
            "#,
        "test",
    );

    let world = world.borrow();
    let part = world
        .seen()
        .find(|part| part.name == "TransformResult")
        .unwrap();
    assert_eq!(part.position, Vec3::new(1.0, 2.0, 3.0));
    assert!((part.rotation * -Vec3::Z - -Vec3::X).length() < 1e-5);
    assert!((part.size - Vec3::new(2.0, 1.0, 0.001)).length() < 1e-4);
}

#[test]
fn raycast_returns_result_object() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local near = Object.block({ Parent = world })
            near.Name = "Near"
            near.Position = Vector3.new(0, 5, 0)
            near:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            near:GetComponent(Collider).Sensor = true
            near:GetComponent(Renderable).Material = Enum.Material.Concrete

            local far = Object.block({ Parent = world })
            far:GetComponent(Geometry).Shape = Enum.Shape.Wedge
            far.Name = "Far"
            far.Position = Vector3.new(0, 5, 10)
            far:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)

            local ray = Ray.new(Vector3.new(0, 5, -20), Vector3.new(0, 0, 40))
            assert(ray.Origin == Vector3.new(0, 5, -20))
            assert(ray.Direction == Vector3.new(0, 0, 40))
            assert(ray.Unit.Direction == Vector3.new(0, 0, 1))
            assert(Ray.new(Vector3.new(), Vector3.new(0, 0, 1)):ClosestPoint(Vector3.new(2, 0, 3)) == Vector3.new(0, 0, 3))
            assert(Ray.new(Vector3.new(), Vector3.new(0, 0, 1)):Distance(Vector3.new(2, 0, 3)) == 2)

            local hit = world:Raycast(ray.Origin, ray.Direction)
            assert(hit ~= nil, "the ray crosses two parts and must hit one")
            assert(hit.Instance == near, "the nearer part is the hit")
            assert(math.abs(hit.Position.Z + 2) < 0.001)
            assert(hit.Normal.Z < -0.99)
            assert(hit.Material == Enum.Material.Concrete)
            assert(hit.Distance > 0)

            local behind = world:Raycast(ray.Origin, ray.Direction, { Exclude = { near } })
            assert(behind ~= nil and behind.Instance == far,
                "excluding the near part must expose the far one")

            assert(world:Raycast(Vector3.new(20, 20, 20), Vector3.new(0, 5, 0)) == nil,
                "a ray through empty space must answer nil")
            "#,
        "raycast",
    );
    assert_eq!(world.borrow().seen().count(), 2);
}

#[test]
fn overlap_query_uses_transform_and_size() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local default = Region3.new()
            assert(default.Transform.Position == Vector3.new())
            assert(default.Size == Vector3.new())
            assert(default == Region3.new(Vector3.new(), Vector3.new()))
            local expanded = Region3.new(
                Vector3.new(-1.1, -2.1, -3.1),
                Vector3.new(1.1, 2.1, 3.1)
            ):ExpandToGrid(2)
            assert(expanded.Transform.Position == Vector3.new())
            assert(expanded.Size == Vector3.new(4, 8, 8))
            assert(not pcall(function() default:ExpandToGrid(0) end))

            local block = Object.block({ Parent = world })
            block.Name = "Block"
            block:RemoveComponent(RigidBody)
            block:GetComponent(Collider).Sensor = true
            block.Position = Vector3.new(0, 5, 0)
            block:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)

            local rotated = Object.block({ Parent = world })
            rotated.Name = "Rotated"
            rotated:RemoveComponent(RigidBody)
            rotated:GetComponent(Geometry).Size = Vector3.new(8, 2, 1)
            rotated.Transform = Transform.new(10, 5, 0) * Transform.Angles(0, math.pi / 4, 0)

            local far = Object.block({ Parent = world })
            far.Name = "Far"
            far:RemoveComponent(RigidBody)
            far.Position = Vector3.new(30, 5, 0)

            local found = world:OverlapBox(Transform.new(0, 5, 0), Vector3.new(2, 2, 2))
            assert(#found == 1 and found[1] == block, "one part sits in that box")

            local empty = world:OverlapBox(
                Transform.new(0, 5, 0), Vector3.new(2, 2, 2), { Exclude = { block } }
            )
            assert(#empty == 0, "excluding the only part leaves nothing")

            local aligned = world:OverlapBox(rotated.Transform, Vector3.new(8, 2, 1))
            assert(#aligned == 1 and aligned[1] == rotated, "an oriented box finds it")

            local sphere = world:OverlapSphere(Vector3.new(30, 5, 0), 3)
            assert(#sphere == 1 and sphere[1] == far, "OverlapSphere replaces InRadius")
            local only = world:OverlapBox(
                Transform.new(0, 5, 0), Vector3.new(64, 64, 64), { Include = { far } }
            )
            assert(#only == 1 and only[1] == far, "Include keeps exactly what it names")
            assert(not pcall(function()
                world:OverlapBox(Transform.new(), Vector3.new(1, 1, 1),
                    { Include = { far }, Exclude = { block } })
            end), "a filter is Include or Exclude, not both")
            "#,
        "overlap",
    );
    assert_eq!(world.borrow().seen().count(), 3);
}

#[test]
fn overlap_query_max_results() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            for index = 1, 105 do
                local part = Object.block({ Parent = world })
                part.Name = "Part" .. index
                part:RemoveComponent(RigidBody)
                part.Position = Vector3.new(0, 5, 0)
            end
            local frame, size = Transform.new(0, 5, 0), Vector3.new(20, 20, 20)
            assert(#world:OverlapBox(frame, size) == 105,
                "an unlimited query answers with everything it found")
            assert(#world:OverlapBox(frame, size, { MaxResults = 20 }) == 20,
                "MaxResults is the only limit, and it is the caller's")
            assert(#world:OverlapBox(frame, size, { MaxResults = 1000 }) == 105,
                "a limit above the count is not a cap")
            assert(#world:OverlapBox(frame, size, { MaxResults = 0 }) == 105,
                "zero means unlimited, matching the params object")
            "#,
        "overlap-limit",
    );
    assert_eq!(world.borrow().seen().count(), 105);
}

#[test]
fn value_types_are_userdata() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local v = Vector3int16.new(1, 2, 3)
            assert(v.X == 1 and v.Y == 2 and tostring(v + Vector3int16.new(2, 3, 4)) == "3, 5, 7")
            assert((v * 2).Z == 6)
            assert((2 * v).Y == 4)
            assert((12 / Vector3int16.new(3, 4, 6)).Z == 2)
            assert(not pcall(function() return v / Vector3int16.new(1, 0, 1) end))

            local r = Region3int16.new(Vector3int16.new(-1, -2, -3), Vector3int16.new(4, 5, 6))
            assert(r.Min.X == -1 and r.Max.Z == 6)
            assert(r == Region3int16.new(Vector3int16.new(-1, -2, -3), Vector3int16.new(4, 5, 6)))

            local faces = Faces.new(Enum.NormalId.Top, Enum.NormalId.Left, Enum.NormalId.Front)
            assert(faces.Top and faces.Left and faces.Front and not faces.Bottom)
            assert(not pcall(function() return Faces.new(Enum.Axis.X) end))

            local axes = Axes.new(Enum.Axis.X, Enum.NormalId.Top, Enum.NormalId.Front)
            assert(axes.X and axes.Y and axes.Z and axes.Right and axes.Bottom and axes.Back)

            local tween = TweenInfo.new(0.25, Enum.EasingStyle.Sine, Enum.EasingDirection.InOut, 2, true, 0.5)
            assert(tween.Time == 0.25 and tween.EasingStyle == Enum.EasingStyle.Sine)
            assert(tween.EasingDirection == Enum.EasingDirection.InOut)
            assert(tween.RepeatCount == 2 and tween.Reverses and tween.DelayTime == 0.5)

            local waypoint = PathWaypoint.new(Vector3.new(1, 2, 3), Enum.PathWaypointAction.Jump)
            assert(waypoint.Position == Vector3.new(1, 2, 3))
            assert(waypoint.Action == Enum.PathWaypointAction.Jump)

            local font = Font.fromName("SourceSans", Enum.FontWeight.Bold, Enum.FontStyle.Italic)
            assert(font.Family == "SourceSans" and font.Weight == Enum.FontWeight.Bold)
            assert(font.Style == Enum.FontStyle.Italic and font.Bold)


            "#,
        "values-test",
    );
}

#[test]
fn attributes_round_trip_all_types() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            assert(part:GetAttribute("Missing") == nil)

            part:SetAttribute("Damage", 25)
            part:SetAttribute("Lethal", true)
            part:SetAttribute("Label", "spike")
            part:SetAttribute("Anchor", Vector3.new(1, 2, 3))
            part:SetAttribute("Screen", Vector2.new(4, 5))
            part:SetAttribute("Tint", Color.new(1, 0, 0.5))
            part:SetAttribute("Home", Transform.new(1, 2, 3))
            part:SetAttribute("Slot", UDim.new(0.5, 12))
            part:SetAttribute("Box", UDim2.new(0, 100, 1, -20))
            part:SetAttribute("Spread", NumberRange.new(2, 8))

            assert(part:GetAttribute("Damage") == 25)
            assert(part:GetAttribute("Lethal") == true)
            assert(part:GetAttribute("Label") == "spike")
            assert(part:GetAttribute("Anchor") == Vector3.new(1, 2, 3))
            assert(part:GetAttribute("Screen") == Vector2.new(4, 5))
            assert(part:GetAttribute("Tint") == Color.new(1, 0, 0.5))
            assert(part:GetAttribute("Home").Position == Vector3.new(1, 2, 3))
            assert(part:GetAttribute("Slot").Scale == 0.5)
            assert(part:GetAttribute("Box").Y.Offset == -20)
            assert(part:GetAttribute("Spread").Max == 8)

            local all = part:GetAttributes()
            local count = 0
            for _ in pairs(all) do count = count + 1 end
            assert(count == 10, "GetAttributes returned " .. count)

            part:SetAttribute("Damage", nil)
            assert(part:GetAttribute("Damage") == nil)

            local copy = part:Clone()
            assert(copy:GetAttribute("Label") == "spike")

            assert(not pcall(function() part:SetAttribute("ASTInternal", 1) end))
            assert(not pcall(function() part:SetAttribute("has space", 1) end))
            part:SetAttribute("Ref", world)
            -- An instance is an attribute value too (the value classes' heir).
            assert(part:GetAttribute("Ref") == world)
            "#,
        "attributes",
    );
}

#[test]
fn changed_signals_are_keyed() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            _G.attr, _G.other, _G.name, _G.broadcast = 0, 0, 0, 0

            part:GetAttributeChangedSignal("Damage"):Connect(function() _G.attr = _G.attr + 1 end)
            part:GetAttributeChangedSignal("Unused"):Connect(function() _G.other = _G.other + 1 end)
            part:GetPropertyChangedSignal("Name"):Connect(function() _G.name = _G.name + 1 end)
            part.AttributeChanged:Connect(function() _G.broadcast = _G.broadcast + 1 end)

            part:SetAttribute("Damage", 5)
            part:SetAttribute("Damage", 5) -- unchanged: must not fire
            part:SetAttribute("Damage", 6)
            part.Name = "Trap"
            "#,
        "signals",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.attr == 2, "attribute signal fired " .. _G.attr .. " times")
            assert(_G.other == 0)
            assert(_G.broadcast == 2)
            assert(_G.name == 1, "property signal fired " .. _G.name .. " times")
            "#,
        "signals-check",
    );
}

#[test]
fn gui_setters_fire_changed_once() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local gui = Instance.new("ScreenGui", world)
            local label = Instance.new("TextLabel", gui)
            local part = Object.block({ Parent = world })
            _G.counts = {}
            for _, name in ipairs({"Text", "Size", "AnchorPoint", "TextSize", "Visible", "ZIndex"}) do
                _G.counts[name] = 0
                label:GetPropertyChangedSignal(name):Connect(function() _G.counts[name] = _G.counts[name] + 1 end)
            end
            _G.counts.Transparency = 0
            part:GetComponent(Renderable):GetPropertyChangedSignal("Transparency"):Connect(function() _G.counts.Transparency = _G.counts.Transparency + 1 end)
            _G.changed = 0
            label.Changed:Connect(function() _G.changed = _G.changed + 1 end)

            label.Text = "hello"
            label.Size = UDim2.new(0, 100, 0, 20)
            label.AnchorPoint = Vector2.new(0.5, 0.5)
            label.TextSize = 18
            label.Visible = false
            label.ZIndex = 3
            part:GetComponent(Renderable).Transparency = 0.5
            "#,
        "gui-signals",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            for name, count in pairs(_G.counts) do
                assert(count == 1, name .. " fired " .. count .. " times")
            end
            assert(_G.changed == 6, "Changed fired " .. _G.changed .. " times")
            "#,
        "gui-signals-check",
    );
}

#[test]
fn tags_indexed_by_tag_service() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local Tags = game:GetService("Tags")
            local part = Object.block({ Parent = world })
            local folder = Instance.new("Folder", world)

            _G.added, _G.removed = 0, 0
            Tags:GetAddedSignal("Lava"):Connect(function() _G.added = _G.added + 1 end)
            Tags:GetRemovedSignal("Lava"):Connect(function() _G.removed = _G.removed + 1 end)

            part:AddTag("Lava")
            folder:AddTag("Lava")
            folder:AddTag("Scenery")

            assert(part:HasTag("Lava"))
            assert(#Tags:GetTagged("Lava") == 2)
            assert(#folder:GetTags() == 2)
            assert(#Tags:GetAllTags() == 2)

            part:RemoveTag("Lava")
            assert(not part:HasTag("Lava"))
            assert(#Tags:GetTagged("Lava") == 1)

            folder:ClearTags()
            assert(#folder:GetTags() == 0)
            assert(#Tags:GetAllTags() == 0)

            local doomed = Object.block({ Parent = world })
            doomed:AddTag("Lava")
            assert(#Tags:GetTagged("Lava") == 1)
            doomed:Destroy()
            assert(#Tags:GetTagged("Lava") == 0)
            "#,
        "tags",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.added == 3, "added fired " .. _G.added .. " times")
            assert(_G.removed == 3, "removed fired " .. _G.removed .. " times")
            "#,
        "tags-check",
    );
}

#[test]
fn ancestry_queries_walk_upward() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local model = Instance.new("Object", world)
            model.Name = "Rig"
            local folder = Instance.new("Folder", model)
            folder.Name = "Limbs"
            local part = Object.block({ Parent = folder })

            assert(part:FindFirstAncestor("Rig") == model)
            assert(part:FindFirstAncestor("Nope") == nil)
            assert(part:FindFirstAncestorOfClass("Object") == model)
            assert(part:FindFirstAncestorWhichIsA("Instance") == folder)
            assert(model:IsAncestorOf(part))
            assert(not part:IsAncestorOf(model))
            assert(model:FindFirstDescendant(part.Name) == part)

            local world = game:GetService("World")
            local Lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
            Lighting:SetAttribute("Preset", "Dusk")
            assert(Lighting:GetAttribute("Preset") == "Dusk")
            local time = game:GetService("Time")
            time:AddTag("Managed")
            assert(time:HasTag("Managed"))
            assert(part:FindFirstAncestorOfClass("World") == world)
            "#,
        "ancestry",
    );
}

#[test]
fn raycast_params() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local wall = Object.block({ Parent = world })
            wall.Name = "Wall"
            wall:RemoveComponent(RigidBody)
            wall:GetComponent(Geometry).Size = Vector3.new(10, 10, 1)
            wall.Position = Vector3.new(0, 0, 10)

            local behind = Object.block({ Parent = world })
            behind.Name = "Behind"
            behind:RemoveComponent(RigidBody)
            behind:GetComponent(Geometry).Size = Vector3.new(10, 10, 1)
            behind.Position = Vector3.new(0, 0, 20)

            local hit = world:Raycast(Vector3.new(0, 0, 0), Vector3.new(0, 0, 30))
            assert(hit ~= nil, "expected a hit")
            assert(hit.Instance == wall)
            assert(math.abs(hit.Distance - 9.5) < 0.01, "distance was " .. hit.Distance)
            assert(hit.Normal.Z < -0.9, "normal faced the wrong way")
            assert(hit.Material == Enum.Material.Plastic)

            local params = RaycastParams.new()
            params.FilterDescendantsInstances = {wall}
            params.FilterType = Enum.RaycastFilterType.Exclude
            assert(world:Raycast(Vector3.new(0, 0, 0), Vector3.new(0, 0, 30), params).Instance == behind)

            params:AddToFilter(behind)
            assert(world:Raycast(Vector3.new(0, 0, 0), Vector3.new(0, 0, 30), params) == nil)

            local only = RaycastParams.new()
            only.FilterType = Enum.RaycastFilterType.Include
            only.FilterDescendantsInstances = {behind}
            assert(world:Raycast(Vector3.new(0, 0, 0), Vector3.new(0, 0, 30), only).Instance == behind)

            wall:GetComponent(Collider).CanQuery = false
            assert((not wall:GetComponent(Collider).Sensor) == true)
            assert(world:Raycast(Vector3.new(0, 0, 0), Vector3.new(0, 0, 30)).Instance == behind)
            wall:GetComponent(Collider).CanQuery = true

            assert(world:Raycast(Vector3.new(0, 500, 0), Vector3.new(0, 10, 0)) == nil)
            "#,
        "raycast",
    );
}

#[test]
fn overlap_queries_bounds_and_geometry() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local function block(name, position, size)
                local part = Object.block({ Parent = world })
                part.Name = name
                part:RemoveComponent(RigidBody)
                part:GetComponent(Geometry).Size = size
                part.Position = position
                return part
            end

            local a = block("A", Vector3.new(0, 50, 0), Vector3.new(4, 4, 4))
            local b = block("B", Vector3.new(3, 50, 0), Vector3.new(4, 4, 4))
            local far = block("Far", Vector3.new(80, 50, 0), Vector3.new(4, 4, 4))

            local box = world:OverlapBox(Transform.new(0, 50, 0), Vector3.new(10, 10, 10))
            assert(#box == 2, "OverlapBox found " .. #box)

            local radius = world:OverlapSphere(Vector3.new(0, 50, 0), 6)
            assert(#radius == 2, "OverlapSphere found " .. #radius)

            local capped = OverlapParams.new()
            capped.MaxResults = 1
            assert(#world:OverlapBox(Transform.new(0, 50, 0), Vector3.new(10, 10, 10), capped) == 1)

            local inside = world:GetObjectsInObject(a)
            assert(#inside == 1 and inside[1] == b, "GetObjectsInObject found " .. #inside)

            assert(world:AreTouchingOthers({a}, 0))
            assert(not world:AreTouchingOthers({far}, 0))
            assert(not world:AreTouchingOthers({a, b}, 0))

            local Physics = game:GetService("Physics")
            Physics:CreateCollisionGroup("Ghost")
            Physics:CollisionGroupSetCollidable("Ghost", "Default", false)
            b:GetComponent(Collider).CollisionGroup = "Ghost"
            assert(b:GetComponent(Collider).CollisionGroup == "Ghost")
            assert(#world:OverlapBox(Transform.new(0, 50, 0), Vector3.new(10, 10, 10)) == 1)

            local ghosts = OverlapParams.new()
            ghosts.CollisionGroup = "Ghost"
            assert(#world:OverlapBox(Transform.new(0, 50, 0), Vector3.new(10, 10, 10), ghosts) == 1)
            "#,
        "overlaps",
    );
}

#[test]
fn shape_casts_sweep_volume() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local left = Object.block({ Parent = world })
            left:RemoveComponent(RigidBody)
            left:GetComponent(Geometry).Size = Vector3.new(4, 10, 1)
            left.Position = Vector3.new(-3, 0, 10)

            local right = Object.block({ Parent = world })
            right:RemoveComponent(RigidBody)
            right:GetComponent(Geometry).Size = Vector3.new(4, 10, 1)
            right.Position = Vector3.new(3, 0, 10)

            assert(world:Raycast(Vector3.new(0, 0, 0), Vector3.new(0, 0, 30)) == nil)

            local swept = world:Blockcast(Transform.new(0, 0, 0), Vector3.new(4, 4, 4), Vector3.new(0, 0, 30))
            assert(swept ~= nil, "a 4 m block should not fit through a 2 m gap")

            local sphere = world:Spherecast(Vector3.new(0, 0, 0), 2, Vector3.new(0, 0, 30))
            assert(sphere ~= nil)

            local probe = Object.block({ Parent = world })
            probe:RemoveComponent(RigidBody)
            probe:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            probe.Position = Vector3.new(0, 0, 0)
            local result = world:Shapecast(probe, Vector3.new(0, 0, 30))
            assert(result ~= nil and result.Instance ~= probe)
            "#,
        "shapecast",
    );
}

#[test]
fn can_touch_disables_touched_event() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.hits = 0
            local pad = Object.block({ Parent = world })
            pad.Name = "Pad"
            pad:RemoveComponent(RigidBody)
            pad:GetComponent(Geometry).Size = Vector3.new(8, 1, 8)
            pad.Position = Vector3.new(0, 0, 0)
            pad:GetComponent(Collider).CanTouch = false
            pad.Touched:Connect(function() _G.hits = _G.hits + 1 end)
            "#,
        "cantouch",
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
        r#"
            assert(_G.hits == 0, "CanTouch = false still fired Touched")
            local pad = world:FindFirstChild("Pad")
            assert((not pad:GetComponent(Collider).Sensor) == true, "CanTouch must not change CanCollide")
            pad:GetComponent(Collider).CanTouch = true
            "#,
        "cantouch-check",
    );
    world
        .borrow_mut()
        .add_player_with_body(2, "bob", Vec3::new(1.0, 0.0, 0.0));
    for _ in 0..4 {
        world.borrow_mut().step(1.0 / 240.0);
        host.dispatch_touches();
    }
    run_checked(
        &host,
        r#"assert(_G.hits >= 1, "re-enabling CanTouch did not restore Touched")"#,
        "cantouch-restore",
    );
}

#[cfg(feature = "physics")]
fn settle(world: &WorldRef, seconds: f32) {
    let steps = (seconds * 240.0) as usize;
    for _ in 0..steps {
        world.borrow_mut().step(1.0 / 240.0);
    }
}

#[cfg(feature = "physics")]
#[test]
fn weld_constraint_attaches_and_breaks() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local anchor = Object.block({ Parent = world })
            anchor.Name = "Anchor"
            anchor:RemoveComponent(RigidBody)
            anchor:GetComponent(Geometry).Size = Vector3.new(4, 1, 4)
            anchor.Position = Vector3.new(0, 50, 0)

            local hanging = Object.block({ Parent = world })
            hanging.Name = "Hanging"
            if not hanging:HasComponent(RigidBody) then hanging:AddComponent(RigidBody) end
            hanging:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            hanging.Position = Vector3.new(0, 46, 0)

            local weld = Instance.new("Weld", anchor)
            weld.Name = "Weld"
            weld.Object0 = anchor
            weld.Object1 = hanging
            assert(weld.Active, "a weld between two live parts is active")
            "#,
        "weld",
    );
    settle(&world, 1.0);
    let held = world
        .borrow()
        .seen()
        .find(|part| part.name == "Hanging")
        .map(|part| part.position.y)
        .unwrap();
    assert!(
        (held - 46.0).abs() < 0.5,
        "welded part should hang in place, was at y = {held}"
    );

    run_checked(
        &host,
        r#"
            local weld = world:FindFirstChild("Anchor"):FindFirstChild("Weld")
            weld.Enabled = false
            assert(not weld.Active)
            "#,
        "weld-off",
    );
    settle(&world, 1.0);
    let dropped = world
        .borrow()
        .seen()
        .find(|part| part.name == "Hanging")
        .map(|part| part.position.y)
        .unwrap();
    assert!(
        dropped < held - 2.0,
        "disabled weld should let the part fall, y = {dropped}"
    );
}

#[cfg(feature = "physics")]
#[test]
fn no_collision_constraint_disables_collision() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local floor = Object.block({ Parent = world })
            floor.Name = "Floor"
            floor:RemoveComponent(RigidBody)
            floor:GetComponent(Geometry).Size = Vector3.new(20, 1, 20)
            floor.Position = Vector3.new(0, 50, 0)

            local faller = Object.block({ Parent = world })
            faller.Name = "Faller"
            faller:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            faller.Position = Vector3.new(0, 56, 0)

            local pass = Instance.new("NoCollisionConstraint", floor)
            pass.Object0 = floor
            pass.Object1 = faller
            assert(pass.Active)
            "#,
        "nocollision",
    );
    settle(&world, 1.5);
    let y = world
        .borrow()
        .seen()
        .find(|part| part.name == "Faller")
        .map(|part| part.position.y)
        .unwrap();
    assert!(
        y < 50.0,
        "a NoCollisionConstraint should let the part fall through the floor, y = {y}"
    );
}

#[cfg(feature = "physics")]
#[test]
fn rope_constraint_limits_length() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local anchor = Object.block({ Parent = world })
            anchor:RemoveComponent(RigidBody)
            anchor:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            anchor.Position = Vector3.new(0, 100, 0)
            local top = Instance.new("Object", anchor)

            local weight = Object.block({ Parent = world })
            weight.Name = "Weight"
            weight:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            weight.Position = Vector3.new(0, 96, 0)
            local bottom = Instance.new("Object", weight)

            local rope = Instance.new("RopeConstraint", anchor)
            rope.Name = "Rope"
            rope.Attachment0 = top
            rope.Attachment1 = bottom
            rope.Length = 10
            assert(rope.Active, "a rope with two parented attachments is active")
            assert(rope.Length == 10)
            "#,
        "rope",
    );
    settle(&world, 4.0);
    let y = world
        .borrow()
        .seen()
        .find(|part| part.name == "Weight")
        .map(|part| part.position.y)
        .unwrap();
    assert!(
        (y - 90.0).abs() < 2.0,
        "rope should hold the weight near y = 90, was {y}"
    );
    run_checked(
        &host,
        r#"
            local rope = world:FindFirstChild("Rope", true)
            assert(rope.CurrentDistance > 8 and rope.CurrentDistance < 12,
                "CurrentDistance read " .. rope.CurrentDistance)
            assert(not pcall(function() rope.CurrentDistance = 5 end))
            "#,
        "rope-reading",
    );
}

#[cfg(feature = "physics")]
#[test]
fn hinge_motor_spins_part() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local base = Object.block({ Parent = world })
            base:RemoveComponent(RigidBody)
            base:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            base.Position = Vector3.new(0, 60, 0)
            local pivot = Instance.new("Object", base)

            local arm = Object.block({ Parent = world })
            arm.Name = "Arm"
            arm:GetComponent(Geometry).Size = Vector3.new(8, 1, 1)
            arm.Position = Vector3.new(0, 60, 0)
            local armPivot = Instance.new("Object", arm)

            local hinge = Instance.new("HingeConstraint", base)
            hinge.Name = "Hinge"
            hinge.Attachment0 = pivot
            hinge.Attachment1 = armPivot
            hinge.ActuatorType = Enum.ActuatorType.Motor
            hinge.AngularVelocity = 6
            hinge.MotorMaxTorque = 100000
            assert(hinge.ActuatorType == Enum.ActuatorType.Motor)
            assert(hinge.AngularVelocity == 6)
            "#,
        "hinge",
    );
    settle(&world, 1.0);
    let spin = world
        .borrow()
        .seen()
        .find(|part| part.name == "Arm")
        .map(|part| part.angular_velocity.length())
        .unwrap();
    assert!(
        spin > 1.0,
        "hinge motor should be spinning the arm, |w| = {spin}"
    );
}

#[cfg(feature = "physics")]
#[test]
fn align_position_moves_part_to_goal() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local mover = Object.block({ Parent = world })
            mover.Name = "Mover"
            mover:GetComponent(Geometry).Size = Vector3.new(0.56, 0.56, 0.56)
            mover.Position = Vector3.new(0, 11.2, 0)
            local here = Instance.new("Object", mover)

            local align = Instance.new("AlignPosition", mover)
            align.Name = "Align"
            align.Mode = Enum.PositionAlignmentMode.OneAttachment
            align.Position = Vector3.new(5.6, 11.2, 0)
            align.MaxForce = 1000000
            align.Responsiveness = 40
            align.Attachment0 = here
            assert(align.Mode == Enum.PositionAlignmentMode.OneAttachment)
            assert(align.Active, "one-attachment AlignPosition needs only Attachment0")
            "#,
        "align",
    );
    settle(&world, 3.0);
    let x = world
        .borrow()
        .seen()
        .find(|part| part.name == "Mover")
        .map(|part| part.position.x)
        .unwrap();
    assert!(
        (x - 5.6).abs() < 0.84,
        "AlignPosition should have pulled the part toward x = 5.6, was {x}"
    );
}

#[test]
fn prismatic_position_signed_hinge_angle_is_twist() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local base = Object.block({ Parent = world })
            base:RemoveComponent(RigidBody)
            base.Position = Vector3.new(0, 20, 0)
            local a0 = Instance.new("Object", base)

            local left = Object.block({ Parent = world })
            left.Name = "Left"
            left.Position = Vector3.new(-3, 20, 0)
            local aLeft = Instance.new("Object", left)
            local slide = Instance.new("PrismaticConstraint", base)
            slide.Name = "Slide"
            slide.Attachment0 = a0
            slide.Attachment1 = aLeft

            local arm = Object.block({ Parent = world })
            arm.Position = Vector3.new(0, 20, 0)
            arm.Transform = Transform.new(0, 20, 0) * Transform.Angles(-0.5, 0, 0)
            local aArm = Instance.new("Object", arm)
            local hinge = Instance.new("HingeConstraint", base)
            hinge.Name = "Hinge"
            hinge.Attachment0 = a0
            hinge.Attachment1 = aArm
            "#,
        "telemetry",
    );
    world.borrow_mut().step(1.0 / 240.0);
    run_checked(
        &host,
        r#"
            local slide = world:FindFirstChild("Slide", true)
            assert(math.abs(slide.CurrentPosition + 3) < 0.2, "CurrentPosition " .. slide.CurrentPosition)
            local hinge = world:FindFirstChild("Hinge", true)
            assert(math.abs(hinge.CurrentAngle + math.deg(0.5)) < 3, "CurrentAngle " .. hinge.CurrentAngle)
            "#,
        "telemetry-read",
    );
}

#[cfg(feature = "physics")]
#[test]
fn vector_force_counteracts_gravity() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local floater = Object.block({ Parent = world })
            floater.Name = "Floater"
            floater:GetComponent(Geometry).Size = Vector3.new(0.56, 0.56, 0.56)
            floater.Position = Vector3.new(0, 8.4, 0)
            local root = Instance.new("Object", floater)

            local force = Instance.new("VectorForce", floater)
            force.Attachment0 = root
            force.RelativeTo = Enum.ActuatorRelativeTo.World
            force.ApplyAtCenterOfMass = true
            -- 2.2 times the 123 kg block's weight.
            force.Force = Vector3.new(0, 2650, 0)
            assert(force.RelativeTo == Enum.ActuatorRelativeTo.World)
            "#,
        "vectorforce",
    );
    settle(&world, 1.0);
    let y = world
        .borrow()
        .seen()
        .find(|part| part.name == "Floater")
        .map(|part| part.position.y)
        .unwrap();
    assert!(y > 8.68, "VectorForce should have lifted the part, y = {y}");
}

#[test]
fn constraint_properties_reject_wrong_types() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local hinge = Instance.new("HingeConstraint")
            local rope = Instance.new("RopeConstraint")
            local weld = Instance.new("Weld")
            local part = Object.block()

            assert(not pcall(function() return rope.AngularVelocity end))
            assert(not pcall(function() return hinge.Length end))
            assert(not pcall(function() return weld.Attachment0 end))
            assert(not pcall(function() return hinge.Object0 end))
            assert(not pcall(function() hinge.Attachment0 = Instance.new("Folder") end), "an end is an Object's frame")
            hinge.Attachment0 = part
            assert(not pcall(function() hinge.ActuatorType = Enum.Material.Glow end))

            assert(hinge:IsA("HingeConstraint") and hinge:IsA("Constraint") and hinge:IsA("Instance"))
            assert(Instance.new("UniversalConstraint"):IsA("Constraint"))
            assert(Instance.new("CylindricalConstraint"):IsA("SlidingBallConstraint"))
            assert(Instance.new("PrismaticConstraint"):IsA("SlidingBallConstraint"))
            assert(not weld:IsA("Constraint"), "Weld is defined by parts, not attachments")
            assert(weld:IsA("Instance"))
            "#,
        "constraint-errors",
    );
}

#[test]
fn non_finite_part_motion_rejected() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part.Position = Vector3.new(1, 2, 3)
            local nan = 0 / 0
            local ok, err = pcall(function() part.Position = Vector3.new(nan, 0, 0) end)
            assert(not ok and tostring(err):find("Position must be finite"), tostring(err))
            ok, err = pcall(function() part.Transform = Transform.new(0, math.huge, 0) end)
            assert(not ok, "an infinite Transform position went in")
            ok, err = pcall(function() part:GetComponent(RigidBody).LinearVelocity = Vector3.new(0, -math.huge, 0) end)
            assert(not ok and tostring(err):find("LinearVelocity must be finite"), tostring(err))
            ok, err = pcall(function() part:GetComponent(RigidBody).AngularVelocity = Vector3.new(nan, nan, nan) end)
            assert(not ok and tostring(err):find("AngularVelocity must be a number"), tostring(err))
            ok, err = pcall(function() part:GetComponent(Geometry).Size = Vector3.new(nan, 1, 1) end)
            assert(not ok and tostring(err):find("Size must be a number"), tostring(err))
            assert(part.Position == Vector3.new(1, 2, 3), "the refused write changed the part")
            "#,
        "non-finite",
    );
    world.borrow_mut().step(1.0 / 60.0);
    assert!(world.borrow().seen().all(|part| part.position.is_finite()));
}

#[test]
fn collision_group_registration_reports_errors() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local Physics = game:GetService("Physics")
            for index = 1, 31 do
                Physics:RegisterCollisionGroup("Group" .. index)
            end
            local ok, err = pcall(function() Physics:RegisterCollisionGroup("OneTooMany") end)
            assert(not ok and tostring(err):find("32 groups"), tostring(err))
            Physics:RegisterCollisionGroup("Group5")

            ok, err = pcall(function() Physics:CollisionGroupSetCollidable("Group1", "Nope", false) end)
            assert(not ok and tostring(err):find("'Nope' is not a registered collision group"), tostring(err))

            local part = Object.block({ Parent = world })
            assert(part:GetComponent(Collider).CollisionGroup == "Default")
            part:GetComponent(Collider).CollisionGroup = "Nope"
            assert(part:GetComponent(Collider).CollisionGroup == "Nope")
            assert(Physics:CollisionGroupsAreCollidable("Nope", "Default"))
            "#,
        "collision-groups",
    );
}

#[test]
fn task_spawn_immediate_defer_after_pass() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.order = {}
            local function note(what) table.insert(_G.order, what) end

            note("before")
            task.spawn(function(a, b)
                note("spawn:" .. a .. b)
            end, "x", "y")
            task.defer(function(a)
                note("defer:" .. a)
            end, "z")
            note("after")
            "#,
        "task-order",
    );
    run_checked(
        &host,
        r#"
            assert(#_G.order == 3, "expected 3 entries, got " .. #_G.order)
            assert(_G.order[1] == "before")
            assert(_G.order[2] == "spawn:xy", "spawn ran " .. tostring(_G.order[2]))
            assert(_G.order[3] == "after")
            "#,
        "task-order-check",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(#_G.order == 4, "defer should have run by the next step")
            assert(_G.order[4] == "defer:z")
            "#,
        "task-defer-check",
    );
}

#[test]
fn task_delay_passes_args_and_cancels() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.fired = {}
            task.delay(0.05, function(tag) table.insert(_G.fired, tag) end, "kept")
            _G.doomed = task.delay(0.05, function() table.insert(_G.fired, "cancelled") end)
            task.cancel(_G.doomed)
            "#,
        "task-delay",
    );
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            assert(#_G.fired == 1, "expected one callback, got " .. #_G.fired)
            assert(_G.fired[1] == "kept", "task.delay dropped its arguments: " .. tostring(_G.fired[1]))
            "#,
        "task-delay-check",
    );
}

#[test]
fn cancelled_delays_removed_from_scheduler() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.order = {}
            for i = 1, 50 do
                task.cancel(task.delay(3600, function() table.insert(_G.order, "leaked") end))
            end
            task.delay(0.10, function() table.insert(_G.order, "late") end)
            task.delay(0.02, function() table.insert(_G.order, "early-a") end)
            task.delay(0.02, function() table.insert(_G.order, "early-b") end)
            task.spawn(function() task.wait(0.05) table.insert(_G.order, "middle") end)
            "#,
        "task-cancel-heap",
    );
    assert_eq!(
        host.ctx.scheduler.borrow().sleeping.len(),
        4,
        "the fifty cancelled delays are not held until their hour is up"
    );
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            assert(#_G.order == 4, "expected four wakes, got " .. #_G.order .. ": " .. table.concat(_G.order, ","))
            assert(table.concat(_G.order, ",") == "early-a,early-b,middle,late", table.concat(_G.order, ","))
            "#,
        "task-cancel-heap-check",
    );
    assert!(host.ctx.scheduler.borrow().sleeping.is_empty());
}

#[test]
fn task_wait_returns_elapsed_and_spawn_isolates_errors() {
    let (_world, host) = host();
    host.run(
        r#"
            _G.elapsed = nil
            _G.survived = false
            task.spawn(function()
                _G.elapsed = task.wait(0.05)
            end)
            task.spawn(function() error("inside") end)
            _G.survived = true
            "#,
        "task-wait",
    )
    .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors.len() == 1 && errors[0].contains("inside"),
        "the spawned error should be logged once: {errors:?}"
    );
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            assert(_G.survived, "an error in task.spawn took down its caller")
            assert(_G.elapsed ~= nil and _G.elapsed >= 0.05, "task.wait returned " .. tostring(_G.elapsed))
            "#,
        "task-wait-check",
    );
}

#[test]
fn task_spawn_accepts_thread() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.ran = false
            local thread = coroutine.create(function(tag)
                _G.ran = tag
            end)
            task.spawn(thread, "threaded")
            assert(_G.ran == "threaded", "a thread handed to task.spawn did not run")
            assert(not pcall(function() task.spawn(42) end))
            "#,
        "task-thread",
    );
}

#[test]
fn spawned_thread_yields() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.waited = nil
            _G.slept = nil
            task.spawn(function()
                _G.waited = world:WaitForChild("LateArrival", 5)
            end)
            task.spawn(function()
                task.wait(0.05)
                _G.slept = true
            end)
            assert(_G.waited == nil, "WaitForChild must not have answered yet")
            "#,
        "task-spawn-yield",
    );
    for _ in 0..4 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            local late = Object.block()
            late.Name = "LateArrival"
            late.Parent = world
            "#,
        "task-spawn-arrive",
    );
    for _ in 0..8 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            assert(_G.waited ~= nil and _G.waited.Name == "LateArrival",
                "a task.spawn thread parked on WaitForChild was never resumed")
            assert(_G.slept, "a task.spawn thread parked on task.wait was never resumed")
            "#,
        "task-spawn-yield-check",
    );
}

#[test]
fn part_centre_of_mass_matches_shape() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local function offset(shape, size)
                local part = Object.block()
                part:GetComponent(Geometry).Size = size
                part.Position = Vector3.new(0, 50, 0)
                if shape then part:GetComponent(Geometry).Shape = shape end
                part.Parent = world
                return part:GetComponent(RigidBody).CenterOfMass - part.Position, part
            end
            local function near(a, b, what)
                assert((a - b).Magnitude < 0.001, what .. " gave " .. tostring(a))
            end

            near(offset(nil, Vector3.new(4, 2, 6)), Vector3.new(), "a block")
            near(offset(Enum.Shape.Ball, Vector3.new(4, 4, 4)), Vector3.new(), "a ball")
            near(offset(Enum.Shape.Truss, Vector3.new(4, 2, 6)), Vector3.new(), "a truss")

            near(offset(Enum.Shape.Wedge, Vector3.new(4, 2, 6)),
                Vector3.new(0, -1 / 3, 1), "a wedge")
            near(offset(Enum.Shape.CornerWedge, Vector3.new(4, 2, 6)),
                Vector3.new(0.5, -0.5, -0.75), "a corner wedge")
            near(offset(Enum.Shape.Pyramid, Vector3.new(4, 2, 6)),
                Vector3.new(0, -0.5, 0), "a pyramid")

            local _, wedge = offset(Enum.Shape.Wedge, Vector3.new(4, 2, 6))
            wedge.Transform = Transform.new(wedge.Position) * Transform.Angles(0, math.pi, 0)
            near(wedge:GetComponent(RigidBody).CenterOfMass - wedge.Position, Vector3.new(0, -1 / 3, -1),
                "a wedge turned around")

            assert(not pcall(function() wedge:GetComponent(RigidBody).CenterOfMass = Vector3.new() end),
                "CenterOfMass must be read-only")
            "#,
        "centre-of-mass",
    );
}

#[test]
fn service_accepted_as_instance_argument() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part.Parent = world
            assert(part:IsDescendantOf(world), "a part in the world descends from it")
            assert(part:IsDescendantOf(game), "and from the DataModel")
            assert(not part:IsDescendantOf((world.Environment or Instance.new("Environment", world))),
                "but not from Lighting")
            assert(world:IsAncestorOf(part), "and the world is its ancestor")

            _G.late = nil
            local storage = game:GetService("Shared")
            task.spawn(function()
                _G.late = storage:WaitForChild("Remotes", 5)
            end)
            "#,
        "service-instance-args",
    );
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            local folder = Instance.new("Folder")
            folder.Name = "Remotes"
            folder.Parent = game:GetService("Shared")
            "#,
        "service-instance-arrive",
    );
    for _ in 0..6 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            assert(_G.late ~= nil and _G.late.Name == "Remotes",
                "WaitForChild on a service never resumed")
            "#,
        "service-instance-check",
    );
}

#[test]
fn random_is_seeded_and_independent() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local a = Random.new(12345)
            local b = Random.new(12345)
            for _ = 1, 20 do
                assert(a:NextNumber() == b:NextNumber(), "same seed diverged")
            end

            local c = Random.new(999)
            assert(Random.new(12345):NextNumber() ~= c:NextNumber(), "different seeds agreed")

            local r = Random.new(7)
            for _ = 1, 200 do
                local n = r:NextNumber()
                assert(n >= 0 and n < 1, "NextNumber out of [0,1): " .. n)
                local scaled = r:NextNumber(10, 20)
                assert(scaled >= 10 and scaled <= 20, "scaled out of range: " .. scaled)
                local i = r:NextInteger(1, 6)
                assert(i >= 1 and i <= 6 and i == math.floor(i), "NextInteger: " .. i)
                assert(r:NextInteger(5, 5) == 5)
            end

            for _ = 1, 50 do
                local v = r:NextUnitVector()
                assert(math.abs(v.Magnitude - 1) < 0.001, "NextUnitVector length " .. v.Magnitude)
            end

            local original = Random.new(42)
            original:NextNumber()
            local fork = original:Clone()
            assert(original:NextNumber() == fork:NextNumber(), "Clone did not copy the stream")

            local list = {}
            for i = 1, 30 do list[i] = i end
            Random.new(3):Shuffle(list)
            local seen = {}
            for i = 1, 30 do
                assert(list[i] ~= nil and not seen[list[i]], "Shuffle lost or duplicated an element")
                seen[list[i]] = true
            end
            "#,
        "random",
    );
}

#[test]
fn datetime_round_trips_constructors() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local moment = DateTime.fromUniversalTime(2026, 8, 28, 17, 42, 9, 250)
            local parts = moment:ToUniversalTime()
            assert(parts.Year == 2026 and parts.Month == 8 and parts.Day == 28)
            assert(parts.Hour == 17 and parts.Minute == 42 and parts.Second == 9)
            assert(parts.Millisecond == 250)

            local iso = moment:ToIsoDate()
            assert(iso == "2026-08-28T17:42:09.250Z", "ISO was " .. iso)
            assert(DateTime.fromIsoDate(iso) == moment, "ISO did not round-trip")

            assert(DateTime.fromUnixTimestamp(moment.UnixTimestamp).UnixTimestamp == moment.UnixTimestamp)
            assert(DateTime.fromUnixTimestampMillis(moment.UnixTimestampMillis) == moment)

            local epoch = DateTime.fromUnixTimestamp(0)
            assert(epoch:ToIsoDate() == "1970-01-01T00:00:00.000Z", epoch:ToIsoDate())
            local before = DateTime.fromUniversalTime(1969, 7, 20, 20, 17, 40, 0)
            assert(before.UnixTimestamp < 0)
            assert(before:ToUniversalTime().Year == 1969)
            assert(before < epoch and epoch > before)

            local leap = DateTime.fromUniversalTime(2024, 2, 29, 12, 0, 0, 0)
            assert(leap:ToUniversalTime().Day == 29 and leap:ToUniversalTime().Month == 2)

            assert(moment:Format("%Y/%m/%d %H:%M:%S.%L") == "2026/08/28 17:42:09.250")
            assert(not pcall(function() return DateTime.fromIsoDate("not a date") end))
            "#,
        "datetime",
    );
}

#[test]
fn rect_and_vector2int16_are_value_types() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local r = Rect.new(2, 3, 10, 8)
            assert(r.Min == Vector2.new(2, 3) and r.Max == Vector2.new(10, 8))
            assert(r.Width == 8 and r.Height == 5)
            assert(r.Size == Vector2.new(8, 5))
            assert(r.Center == Vector2.new(6, 5.5))
            assert(Rect.new(Vector2.new(2, 3), Vector2.new(10, 8)) == r)
            assert(Rect.new(10, 8, 2, 3) == r)

            local v = Vector2int16.new(3, -4)
            assert(v.X == 3 and v.Y == -4)
            assert(v + Vector2int16.new(1, 1) == Vector2int16.new(4, -3))
            assert(v - Vector2int16.new(1, 1) == Vector2int16.new(2, -5))
            assert(v * 2 == Vector2int16.new(6, -8))
            assert(v * Vector2int16.new(2, 2) == Vector2int16.new(6, -8))
            assert(-v == Vector2int16.new(-3, 4))
            assert(Vector2int16.new(2.9, -2.9) == Vector2int16.new(2, -2))
            "#,
        "rect",
    );
}

#[test]
fn clone_remaps_self_references() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local template = Instance.new("Object")
            template.Name = "Rig"
            local root = Object.block({ Parent = template })
            root:RemoveComponent(RigidBody)
            root.Position = Vector3.new(0, 100, 0)
            local wheel = Object.block({ Parent = template })
            wheel:RemoveComponent(RigidBody)
            wheel.Position = Vector3.new(4, 100, 0)
            template:AddComponent(Animator, { SkeletonRoot = root })

            local weld = Instance.new("Weld", root)
            weld.Object0 = root
            weld.Object1 = wheel

            template:SetAttribute("Inside", wheel)

            local outside = Object.block({ Parent = world })
            template:SetAttribute("Outside", outside)

            local copy = template:Clone()
            copy.Parent = world

            local copyRoot = copy:GetComponent(Animator).SkeletonRoot
            assert(copyRoot == copy:GetChildren()[1],
                "SkeletonRoot still names the template's part")
            assert(copyRoot ~= root, "SkeletonRoot is the template's root")
            local copiedWeld = copyRoot:FindFirstChildOfClass("Weld")
            assert(copiedWeld.Object0 == copyRoot, "Weld.Object0 escaped the clone")
            assert(copiedWeld.Object1 ~= wheel, "Weld.Object1 still binds the template")
            assert(copiedWeld.Object1.Parent == copy, "Weld.Object1 left the clone")
            assert(copy:GetAttribute("Inside") ~= wheel, "the Inside attribute kept the template's part")
            assert(copy:GetAttribute("Inside").Parent == copy)
            assert(copy:GetAttribute("Outside") == outside,
                "a reference outside the copy must not be rewritten")

            copy:MoveTo(Vector3.new(0, 500, 0))
            assert(copyRoot.Position.X == 0,
                "MoveTo moved the copy's parts apart: " .. tostring(copyRoot.Position))
            "#,
        "clone-refs",
    );
}

#[test]
fn move_to_lifts_model_clear_of_overlap() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local ground = Object.block({ Parent = world })
            ground:RemoveComponent(RigidBody)
            ground:GetComponent(Geometry).Size = Vector3.new(100, 4, 100)
            ground.Position = Vector3.new(0, 0, 0)   -- top at y = 2

            -- The group's own frame is its pivot: the body sits on it.
            local model = Instance.new("Object", world)
            model.Position = Vector3.new(200, 200, 0)
            local body = Object.block({ Parent = model })
            body:RemoveComponent(RigidBody)
            body:GetComponent(Geometry).Size = Vector3.new(4, 8, 4)
            body.LocalPosition = Vector3.zero

            model:MoveTo(Vector3.new(0, 0, 0))
            assert(body.Position.Y == 6, "MoveTo left the model buried: " .. tostring(body.Position))

            model:MoveTo(Vector3.new(0, 400, 0))
            assert(body.Position.Y == 400, tostring(body.Position))

            local marker = Object.block({ Parent = world })
            marker:RemoveComponent(RigidBody)
            marker:GetComponent(Collider).Sensor = true
            marker:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            marker.Position = Vector3.new(0, 800, 0)
            model:MoveTo(Vector3.new(0, 800, 0))
            assert(body.Position.Y == 800, tostring(body.Position))
            "#,
        "move-to",
    );
}

#[test]
fn noop_property_write_skips_changed() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local frame = Instance.new("Frame")
            frame.Parent = Instance.new("ScreenGui", world)
            local fired = 0
            frame.Changed:Connect(function(property)
                if property == "Visible" then fired = fired + 1 end
            end)
            frame.Visible = true      -- already true
            task.wait()
            assert(fired == 0, "a no-op write raised Changed " .. fired .. " times")
            frame.Visible = false
            task.wait()
            assert(fired == 1, "a real change raised Changed " .. fired .. " times")
            "#,
        "changed",
    );
}

#[test]
fn model_pivot_without_primary_part() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local model = Instance.new("Object", world)
            model.Name = "Rig"
            local function block(position, size)
                local part = Object.block({ Parent = model })
                part:RemoveComponent(RigidBody)
                part:GetComponent(Geometry).Size = size
                part.Position = position
                return part
            end
            local a = block(Vector3.new(0, 100, 0), Vector3.new(4, 4, 4))
            local b = block(Vector3.new(8, 100, 0), Vector3.new(4, 4, 4))

            -- The group's frame is its pivot (where it was made), whatever
            -- its parts' bounds.
            assert(model.Transform.Position == Vector3.zero, tostring(model.Transform.Position))

            local frame, size = model:GetBoundingBox()
            assert(size == Vector3.new(12, 4, 4), tostring(size))
            assert(model:GetExtentsSize() == size)
            assert(frame.Position == Vector3.new(4, 100, 0))

            model:PivotTo(Transform.new(0, 200, 0))
            assert(model.Transform.Position == Vector3.new(0, 200, 0))
            assert(a.Position == Vector3.new(0, 300, 0), "the parts rode along: " .. tostring(a.Position))
            assert((b.Position - a.Position) == Vector3.new(8, 0, 0), "PivotTo deformed the model")

            model:TranslateBy(Vector3.new(0, 10, 0))
            assert(model.Transform.Position == Vector3.new(0, 210, 0))

            assert(model:GetScale() == 1)
            model:ScaleTo(2)
            assert(model:GetScale() == 2)
            assert(a:GetComponent(Geometry).Size == Vector3.new(8, 8, 8), tostring(a:GetComponent(Geometry).Size))
            model:ScaleTo(2)
            assert(a:GetComponent(Geometry).Size == Vector3.new(8, 8, 8), "ScaleTo compounded: " .. tostring(a:GetComponent(Geometry).Size))
            model:ScaleTo(1)
            assert(a:GetComponent(Geometry).Size == Vector3.new(4, 4, 4), "ScaleTo(1) did not restore: " .. tostring(a:GetComponent(Geometry).Size))

            local before = model.Transform
            a.Transform = Transform.new(50, 50, 50)
            assert(model.Transform == before, "a part's move moved its group")
            -- Moving a part leaves the group's frame where it is.

            local folder = Instance.new("Folder")
            assert(not pcall(function() return folder.Transform end))
            assert(not pcall(function() return folder:PivotTo(Transform.new()) end))
            "#,
        "model",
    );
}

#[test]
fn run_service_phase_order() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local Time = game:GetService("Time")
            _G.phases = {}
            local function note(what)
                return function() table.insert(_G.phases, what) end
            end
            Time.BeforeAnimation:Connect(note("BeforeAnimation"))
            Time.BeforeSimulation:Connect(note("BeforeSimulation"))
            Time.Update:Connect(note("Update"))
            -- Render is the client's (this host is the server's).
            assert(not pcall(function() Time.Render:Connect(note("Render")) end))
            "#,
        "phases",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local Time = game:GetService("Time")
            local order = table.concat(_G.phases, ",")
            assert(
                order == "BeforeAnimation,BeforeSimulation,Update",
                "frame order was " .. order
            )
            assert(Time.Running or Time.Editing, "one of the two must hold")
            "#,
        "phases-check",
    );
}

#[test]
fn wait_for_child_blocks_until_added() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.found = nil
            _G.timedOut = "unset"
            local folder = Instance.new("Folder", world)
            folder.Name = "Late"

            local now = Object.block({ Parent = folder })
            now.Name = "Present"
            assert(folder:WaitForChild("Present") == now, "the fast path did not fire")

            task.spawn(function()
                _G.found = folder:WaitForChild("Arriving")
            end)
            task.spawn(function()
                _G.timedOut = folder:WaitForChild("NeverComes", 0.05)
            end)
            assert(_G.found == nil, "WaitForChild returned before the child existed")
            "#,
        "waitforchild",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.found == nil, "still should not have resolved")
            local arriving = Object.block({ Parent = world:FindFirstChild("Late") })
            arriving.Name = "Arriving"
            "#,
        "waitforchild-arrive",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.found ~= nil, "WaitForChild did not resume when the child appeared")
            assert(_G.found.Name == "Arriving")
            "#,
        "waitforchild-check",
    );
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
            assert(_G.timedOut == nil, "a timed-out WaitForChild should return nil, got " .. tostring(_G.timedOut))
            local world = game:GetService("World")
            assert(world:WaitForChild("Late", 0.1) ~= nil)
            assert(game:GetService("Shared"):WaitForChild("Nothing", 0.01) == nil)
            "#,
        "waitforchild-timeout",
    );
}

#[test]
fn destroying_fires_before_teardown() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.seen = {}
            local folder = Instance.new("Folder", world)
            folder.Name = "Doomed"
            folder:SetAttribute("Score", 7)
            folder:AddTag("Marked")
            folder.Destroying:Connect(function()
                table.insert(_G.seen, folder.Name .. ":" .. folder.ClassName)
                assert(folder:GetAttribute("Score") == 7, "attributes are readable")
                assert(folder:HasTag("Marked"), "tags are readable")
                assert(#folder:GetChildren() == 1, "children are readable")
                assert(folder:GetChildren()[1].Name == "Child", "a child is readable")
                assert(folder.Parent == nil, "the instance is already detached")
                assert(not pcall(function() folder.Parent = world end), "no reparenting the dead")
            end)

            local child = Object.block({ Parent = folder })
            child.Name = "Child"
            child.Destroying:Connect(function()
                table.insert(_G.seen, "child:" .. child.Name)
            end)
            world.ChildRemoved:Connect(function(removed)
                table.insert(_G.seen, "removed:" .. removed.Name .. ":" .. removed.ClassName)
            end)
            world.DescendantRemoving:Connect(function(removed)
                table.insert(_G.seen, "leaving:" .. removed.Name)
            end)

            folder:Destroy()
            assert(folder.Parent == nil)
            "#,
        "destroying",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local joined = table.concat(_G.seen, ",")
            assert(
                joined == "leaving:Doomed,leaving:Child,removed:Doomed:Folder,Doomed:Folder,child:Child",
                "the lifecycle signals ran as " .. joined
            )
            "#,
        "destroying-check",
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local folder = world:FindFirstChild("Doomed")
            assert(folder == nil, "a destroyed instance is not found")
            "#,
        "destroying-after",
    );
}

#[test]
fn failed_constructor_no_side_effects() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.gone = Instance.new("Folder", world)
            _G.gone:Destroy()
            "#,
        "refused-setup",
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    let before = world.borrow().instances().len();
    let capacity = world.borrow().instances().capacity();
    run_checked(
        &host,
        r#"
            local gone = _G.gone
            for _ = 1, 200 do
                assert(not pcall(Instance.new, "Decal", world), "the schema refuses")
                assert(not pcall(Instance.new, "Part", 5), "a number is no parent")
                assert(not pcall(Instance.new, "Part", gone), "the dead take no children")
            end
            "#,
        "refused",
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    let arena = &world.borrow().data_model.instances;
    assert_eq!(
        arena.len(),
        before,
        "a refused constructor grew the DataModel"
    );
    assert!(
        arena.capacity() <= capacity + 1,
        "the slots of refused instances were not given back: {} from {capacity}",
        arena.capacity()
    );
    assert_eq!(
        arena.event_count(),
        0,
        "events about instances that never were"
    );
    arena.check_invariants().unwrap();
}

#[test]
#[cfg(feature = "ui")]
fn tracking_and_line_height_affect_bounds() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local function label(): TextLabel
                local instance = Instance.new("TextLabel", screen)
                instance.Size = UDim2.fromOffset(400, 200)
                instance.Text = "Tracking"
                instance.TextSize = 16
                return instance
            end

            local plain = label()
            local tracked = label()
            tracked.LetterSpacing = 4
            assert(tracked.LetterSpacing == 4)
            assert(
                tracked.TextBounds.X > plain.TextBounds.X,
                "spacing widens the run: " .. tostring(tracked.TextBounds.X)
                    .. " vs " .. tostring(plain.TextBounds.X)
            )
            assert(
                math.abs(tracked.TextBounds.Y - plain.TextBounds.Y) < 0.01,
                "and leaves the height alone"
            )

            local tight = label()
            tight.LetterSpacing = -1
            assert(tight.TextBounds.X < plain.TextBounds.X, "a negative tightens it")

            local single = label()
            single.LineHeight = 2
            assert(
                math.abs(single.TextBounds.Y - plain.TextBounds.Y) < 0.01,
                "a single line ignores LineHeight: " .. tostring(single.TextBounds.Y)
            )
            local pair = label()
            pair.Text = "two\nlines"
            local loose = label()
            loose.Text = "two\nlines"
            loose.LineHeight = 2
            assert(
                loose.TextBounds.Y > pair.TextBounds.Y,
                "two lines do not: " .. tostring(loose.TextBounds.Y)
                    .. " vs " .. tostring(pair.TextBounds.Y)
            )
            "#,
        "tracking",
    );
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "script logged {logs:?}");
}

#[test]
fn corners_rounds_named_corners() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local function frame(name: string): Frame
                local instance = Instance.new("Frame", screen)
                instance.Name = name
                instance.Size = UDim2.fromOffset(100, 40)
                return instance
            end

            local all = frame("All")
            all.Corners = 8
            assert(all.Corners.TopLeft == 8 and all.Corners.BottomRight == 8)

            local listed = frame("Listed")
            listed.Corners = { 8, 8, 0, 0 }
            assert(listed.Corners.TopLeft == 8 and listed.Corners.TopRight == 8)
            assert(listed.Corners.BottomRight == 0 and listed.Corners.BottomLeft == 0)

            local sided = frame("Sided")
            sided.Corners = { Top = 12 }
            assert(sided.Corners.TopLeft == 12 and sided.Corners.TopRight == 12)
            assert(sided.Corners.BottomLeft == 0)

            local mixed = frame("Mixed")
            mixed.Corners = { Top = 12, TopLeft = 0 }
            assert(mixed.Corners.TopLeft == 0 and mixed.Corners.TopRight == 12)

            local plain = frame("Plain")
            plain.CornerRadius = 6
            assert(plain.Corners.TopLeft == 6 and plain.Corners.BottomRight == 6)

            assert(not pcall(function() plain.Corners = "round" end))
            "#,
        "corners",
    );
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "script logged {logs:?}");

    let world = world.borrow();
    let radii = |name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .and_then(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => Some(gui.radii()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name} exists"))
    };
    assert_eq!(radii("Listed"), [8.0, 8.0, 0.0, 0.0]);
    assert_eq!(radii("Sided"), [12.0, 12.0, 0.0, 0.0]);
    assert_eq!(radii("Mixed"), [0.0, 12.0, 0.0, 0.0]);
    assert_eq!(radii("Plain"), [6.0; 4]);
}

#[test]
fn opacity_applies_to_descendants() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local panel = Instance.new("Frame", screen)
            panel.Name = "Panel"
            panel.Size = UDim2.fromOffset(200, 100)
            panel.Opacity = 0.5
            assert(panel.Opacity == 0.5)

            local label = Instance.new("TextLabel", panel)
            label.Name = "Inner"
            label.Size = UDim2.fromOffset(100, 20)
            label.Opacity = 0.5

            local plain = Instance.new("TextLabel", panel)
            plain.Name = "Plain"
            plain.Size = UDim2.fromOffset(100, 20)
            assert(plain.Opacity == 1, "opaque unless asked otherwise")
            "#,
        "group-opacity",
    );
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "script logged {logs:?}");

    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let opacity = |name: &str| {
        laid_out
            .iter()
            .find(|rect| {
                world
                    .node(rect.instance_id)
                    .is_some_and(|node| node.name == name)
            })
            .unwrap_or_else(|| panic!("{name} was laid out"))
            .opacity
    };
    assert!((opacity("Panel") - 0.5).abs() < 0.001);
    assert!(
        (opacity("Plain") - 0.5).abs() < 0.001,
        "a child with no fade of its own still takes its parent's"
    );
    assert!(
        (opacity("Inner") - 0.25).abs() < 0.001,
        "and one with its own multiplies, got {}",
        opacity("Inner")
    );
}

#[test]
fn stack_measures_before_placing() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)

            local row = Instance.new("Frame", screen)
            row.Name = "Row"
            row.Size = UDim2.new(0, 300, 0, 60)

            local stack = row:AddComponent(Layout)
            stack.Flow = Enum.Flow.Row
            stack.Gap = 10
            stack.Justify = Enum.Justify.Center
            stack.Align = Enum.Align.Center
            assert(stack.Gap.Offset == 10, "a plain number is a pixel gap")
            assert(stack.Flow == Enum.Flow.Row)
            assert(stack.Justify == Enum.Justify.Center)

            for index = 1, 3 do
                local cell = Instance.new("Frame", row)
                cell.Name = "Cell" .. index
                cell.Size = UDim2.fromOffset(40, 20)
            end

            local grown = Instance.new("Frame", screen)
            grown.Name = "Grown"
            grown.Position = UDim2.fromOffset(0, 100)
            grown.Size = UDim2.new(0, 300, 0, 60)
            local growStack = grown:AddComponent(Layout)
            growStack.Flow = Enum.Flow.Row
            growStack.Gap = 10
            for index = 1, 3 do
                local cell = Instance.new("Frame", grown)
                cell.Name = "Grow" .. index
                cell.Size = UDim2.fromOffset(40, 20)
                if index == 2 then
                    cell.Grow = 1
                    assert(cell.Grow == 1)
                end
            end

            local column = Instance.new("Frame", screen)
            column.Name = "Column"
            column.Position = UDim2.fromOffset(0, 200)
            column.Size = UDim2.new(0, 100, 0, 200)
            local columnStack = column:AddComponent(Layout)
            columnStack.Flow = Enum.Flow.ColumnReverse
            columnStack.Align = Enum.Align.Stretch
            for index = 1, 2 do
                local cell = Instance.new("Frame", column)
                cell.Name = "Stacked" .. index
                cell.Size = UDim2.fromOffset(30, 50)
            end

            assert(not pcall(function() return row.Flow end), "Flow belongs to Stack")
            "#,
        "stack-layout",
    );
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "stack script logged {logs:?}");

    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let names: Vec<String> = laid_out
        .iter()
        .filter_map(|rect| {
            world
                .node(rect.instance_id)
                .map(|node| format!("{} {}x{}@{},{}", node.name, rect.w, rect.h, rect.x, rect.y))
        })
        .collect();
    let rect = |name: &str| {
        laid_out
            .iter()
            .find(|rect| {
                world
                    .node(rect.instance_id)
                    .is_some_and(|node| node.name == name)
            })
            .unwrap_or_else(|| panic!("{name} was laid out; got {names:?}"))
    };

    assert!(
        (rect("Cell1").x - 80.0).abs() < 0.5,
        "got {}",
        rect("Cell1").x
    );
    assert!(
        (rect("Cell2").x - 130.0).abs() < 0.5,
        "got {}",
        rect("Cell2").x
    );
    assert!(
        (rect("Cell3").x - 180.0).abs() < 0.5,
        "got {}",
        rect("Cell3").x
    );
    assert!(
        (rect("Cell1").y - 20.0).abs() < 0.5,
        "got {}",
        rect("Cell1").y
    );

    assert!((rect("Grow1").w - 40.0).abs() < 0.5);
    assert!(
        (rect("Grow2").w - 200.0).abs() < 0.5,
        "the growing child takes the leftover, got {}",
        rect("Grow2").w
    );
    assert!(
        (rect("Grow3").x + rect("Grow3").w - 300.0).abs() < 0.5,
        "and the row still ends where it ends, got {}",
        rect("Grow3").x + rect("Grow3").w
    );

    assert!(
        rect("Stacked1").y > rect("Stacked2").y,
        "ColumnReverse puts the first child last"
    );
    assert!(
        (rect("Stacked1").w - 100.0).abs() < 0.5,
        "Align.Stretch fills the cross axis"
    );
}

#[test]
fn row_stretch_matches_tallest_auto_sized_child() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)

            local row = Instance.new("Frame", screen)
            row.Name = "Row"
            row.Size = UDim2.new(0, 300, 0, 0)
            -- A row as tall as its tallest card, the cards stretched to it.
            row.AutomaticSize = Enum.AutomaticSize.Y
            local stack = row:AddComponent(Layout)
            stack.Flow = Enum.Flow.Row
            stack.Align = Enum.Align.Stretch

            local short = Instance.new("Frame", row)
            short.Name = "Short"
            short.Size = UDim2.new(0, 100, 0, 0)
            short.AutomaticSize = Enum.AutomaticSize.Y
            local line = Instance.new("Frame", short)
            line.Size = UDim2.new(1, 0, 0, 20)

            local tall = Instance.new("Frame", row)
            tall.Name = "Tall"
            tall.LayoutOrder = 2
            tall.Size = UDim2.new(0, 100, 0, 0)
            tall.AutomaticSize = Enum.AutomaticSize.Y
            -- Words that wrap: four lines once laid out, one at first guess.
            local words = Instance.new("Frame", tall)
            words.Size = UDim2.new(1, 0, 0, 0)
            words.AutomaticSize = Enum.AutomaticSize.Y
            local flow = words:AddComponent(Layout)
            flow.Flow = Enum.Flow.Row
            flow.Wrap = true
            for index = 1, 4 do
                local word = Instance.new("Frame", words)
                word.LayoutOrder = index
                word.Size = UDim2.fromOffset(60, 20)
            end
            "#,
        "stack-stretch-auto",
    );
    assert!(host.drain_logs().is_empty());
    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let height = |name: &str| {
        laid_out
            .iter()
            .find(|rect| {
                world
                    .node(rect.instance_id)
                    .is_some_and(|node| node.name == name)
            })
            .unwrap_or_else(|| panic!("{name} was laid out"))
            .h
    };
    assert!(
        (height("Tall") - 80.0).abs() < 0.5,
        "the tall card keeps its content, got {}",
        height("Tall")
    );
    assert!(
        (height("Row") - 80.0).abs() < 0.5,
        "the row grows to it, got {}",
        height("Row")
    );
    assert!(
        (height("Short") - 80.0).abs() < 0.5,
        "and the short card stretches along, got {}",
        height("Short")
    );
}

#[test]
fn free_child_ignored_by_stack() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)

            local row = Instance.new("Frame", screen)
            row.Name = "Row"
            row.Size = UDim2.fromOffset(0, 40)
            row.AutomaticSize = Enum.AutomaticSize.X
            local stack = row:AddComponent(Layout)
            stack.Flow = Enum.Flow.Row
            stack.Gap = 10

            local marker = Instance.new("Frame", row)
            marker.Name = "Marker"
            marker.Layout = Enum.Layout.Free
            marker.Position = UDim2.fromOffset(7, 3)
            marker.Size = UDim2.fromOffset(13, 3)
            assert(marker.Layout == Enum.Layout.Free)

            for index = 1, 3 do
                local cell = Instance.new("Frame", row)
                cell.Name = "Free" .. index
                cell.Size = UDim2.fromOffset(40, 20)
            end

            local plain = Instance.new("Frame", screen)
            plain.Name = "Plain"
            assert(plain.Layout == Enum.Layout.Flow, "in the flow by default")
            "#,
        "free-layout",
    );
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "free-layout script logged {logs:?}");

    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let rect = |name: &str| {
        laid_out
            .iter()
            .find(|rect| {
                world
                    .node(rect.instance_id)
                    .is_some_and(|node| node.name == name)
            })
            .unwrap_or_else(|| panic!("{name} was laid out"))
    };

    assert!(
        (rect("Free1").x - 0.0).abs() < 0.5,
        "got {}",
        rect("Free1").x
    );
    assert!(
        (rect("Free2").x - 50.0).abs() < 0.5,
        "got {}",
        rect("Free2").x
    );
    assert!(
        (rect("Free3").x - 100.0).abs() < 0.5,
        "got {}",
        rect("Free3").x
    );
    assert!((rect("Row").w - 140.0).abs() < 0.5, "got {}", rect("Row").w);
    assert!(
        (rect("Marker").x - 7.0).abs() < 0.5,
        "got {}",
        rect("Marker").x
    );
    assert!(
        (rect("Marker").y - 3.0).abs() < 0.5,
        "got {}",
        rect("Marker").y
    );
    assert!((rect("Marker").w - 13.0).abs() < 0.5);
}

#[test]
fn automatic_size_measures_text_for_stack() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local chip = Instance.new("Frame", screen)
            chip.Name = "Chip"
            chip.Size = UDim2.new(0, 400, 0, 28)

            local stack = chip:AddComponent(Layout)
            stack.Gap = 6
            stack.Align = Enum.Align.Center

            local avatar = Instance.new("Frame", chip)
            avatar.Name = "Avatar"
            avatar.Size = UDim2.fromOffset(20, 20)
            avatar.LayoutOrder = 1

            local name = Instance.new("TextLabel", chip)
            name.Name = "Who"
            name.LayoutOrder = 2
            name.Text = "rendives"
            name.TextSize = 12
            name.AutomaticSize = Enum.AutomaticSize.XY
            name.Size = UDim2.fromOffset(0, 0)

            local handle = Instance.new("TextLabel", chip)
            handle.Name = "Handle"
            handle.LayoutOrder = 3
            handle.Text = "@ren"
            handle.TextSize = 12
            handle.AutomaticSize = Enum.AutomaticSize.XY
            handle.Size = UDim2.fromOffset(0, 0)
            "#,
        "auto-size-stack",
    );
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "script logged {logs:?}");

    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let rect = |name: &str| {
        laid_out
            .iter()
            .find(|rect| {
                world
                    .node(rect.instance_id)
                    .is_some_and(|node| node.name == name)
            })
            .unwrap_or_else(|| panic!("{name} was laid out"))
    };
    let who = rect("Who");
    let handle = rect("Handle");
    assert!(
        who.w > 20.0 && who.h > 8.0,
        "an auto-sized label takes the size of its text, got {}x{}",
        who.w,
        who.h
    );
    assert!(
        handle.w < who.w,
        "'@ren' is narrower than 'rendives', got {} vs {}",
        handle.w,
        who.w
    );
    assert!((who.x - 26.0).abs() < 0.5, "got {}", who.x);
    assert!(
        (handle.x - (who.x + who.w + 6.0)).abs() < 0.5,
        "the handle follows the name, got {} after {}",
        handle.x,
        who.x + who.w
    );
}

#[test]
fn paint_components_apply_to_parent() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local card = Instance.new("Frame", screen)
            card.Name = "Card"
            card.Size = UDim2.new(0, 320, 0, 160)
            card.CornerRadius = 16

            local gradient = card:AddComponent(Gradient)
            gradient.Stops = { Color.fromRGB(123, 114, 232), Color.fromRGB(61, 51, 153) }
            gradient.Direction = Vector2.new(0, 1)
            assert(#gradient.Stops == 2)
            assert(gradient.Stops[1].At == 0 and gradient.Stops[2].At == 1)
            assert(gradient.Stops[1].Opacity == 1)
            assert(gradient.Sweep == Enum.GradientSweep.Linear)
            assert(gradient.Paints == Enum.PaintTarget.Fill)

            gradient.Stops = {
                { At = 0, Color = Color.new(1, 1, 1), Opacity = 0.4 },
                { At = 1, Color = Color.new(1, 1, 1), Opacity = 0 },
            }
            assert(math.abs(gradient.Stops[1].Opacity - 0.4) < 0.001)
            assert(gradient.Stops[2].Opacity == 0)

            gradient.Sweep = Enum.GradientSweep.Radial
            gradient.Origin = Vector2.new(0.5, 0)
            gradient.Reach = 0.75
            gradient.Round = true
            assert(gradient.Sweep == Enum.GradientSweep.Radial)
            assert(gradient.Origin.Y == 0)
            assert(math.abs(gradient.Reach - 0.75) < 0.001)
            assert(gradient.Round == true)

            local shadow = card:AddComponent(Shadow)
            shadow.Color = Color.new(0, 0, 0)
            shadow.Opacity = 0.5
            shadow.Blur = 24
            shadow.Spread = -2
            shadow.Cast = Vector2.new(0, 8)
            assert(math.abs(shadow.Opacity - 0.5) < 0.001)
            assert(shadow.Blur == 24)
            assert(shadow.Spread == -2, "a spread may be negative")
            assert(shadow.Cast.Y == 8)
            assert(not pcall(function() return shadow.Inset end), "an inner shadow is an InnerShadow")
            assert(shadow.Enabled == true)
            local lip = card:AddComponent(InnerShadow, { Opacity = 0.2 })
            assert(lip.Cast == Vector2.new(0, 1) and lip.Color == Color.new(1, 1, 1))

            local stroke = card:AddComponent(Stroke)
            stroke.Thickness = 2
            stroke.Alignment = Enum.StrokeAlign.Outside
            stroke.Transparency = 1 - (0.25)
            assert(stroke.Alignment == Enum.StrokeAlign.Outside)
            assert(math.abs(stroke.Transparency - 0.75) < 0.001)

            assert(not pcall(function() return stroke.Blur end))
            assert(not pcall(function() return gradient.Cast end))
            local light = Instance.new("PointLight")
            light.Color = Color.new(1, 0, 0)
            assert(light.Color == Color.new(1, 0, 0), "Shadow.Color must not shadow Light.Color")

            assert(Color.fromHex('#7B72E8') == Color.fromRGB(123, 114, 232))
            assert(Color.fromHex('7b72e8') == Color.fromRGB(123, 114, 232))
            assert(Color.fromHex('#FFF') == Color.new(1, 1, 1))
            assert(Color.toHex(Color.fromRGB(5, 5, 6)) == '#050506')
            assert(not pcall(function() return Color.fromHex('#12345') end))
            "#,
        "paint-components",
    );

    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let card = laid_out
        .iter()
        .find(|rect| {
            world
                .node(rect.instance_id)
                .is_some_and(|node| node.name == "Card")
        })
        .expect("the card was laid out");
    let decor = card
        .component
        .decor
        .as_ref()
        .expect("the paint siblings resolved onto their parent");
    let gradient = decor
        .fill_gradient
        .as_ref()
        .expect("the fill took the ramp");
    assert_eq!(gradient.style, GradientStyle::Radial);
    assert_eq!(gradient.stops.len(), 2);
    assert!(
        (gradient.aspect - 2.0).abs() < 0.01,
        "a round sweep follows the 320x160 card's aspect, got {}",
        gradient.aspect
    );
    assert_eq!(decor.stroke_align, StrokeAlign::Outside);
    assert_eq!(decor.shadows.len(), 2, "a Shadow and an InnerShadow");
    assert_eq!(decor.shadows[0].blur, 24.0);
    assert_eq!(decor.shadows[0].spread, -2.0);
    assert!(!decor.shadows[0].inset);
    assert!(decor.shadows[1].inset);
}

#[test]
fn backdrops_and_dashed_strokes_resolve_and_save() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local glass = Instance.new("Frame", screen)
            glass.Name = "Glass"
            glass.Size = UDim2.new(0, 200, 0, 40)
            glass.BackgroundTransparency = 0.4

            local backdrop = glass:AddComponent(Backdrop)
            assert(backdrop.Blur == 16 and backdrop.Saturation == 1 and backdrop.Enabled)
            backdrop.Blur = 20
            backdrop.Saturation = 1.3
            assert(backdrop.Blur == 20)
            assert(math.abs(backdrop.Saturation - 1.3) < 0.001)
            assert(backdrop.Kind == "Backdrop")

            local stroke = glass:AddComponent(Stroke)
            assert(stroke.DashLength == 0 and stroke.DashGap == 0, "strokes start solid")
            stroke.DashLength = 4
            stroke.DashGap = 3
            assert(stroke.DashLength == 4 and stroke.DashGap == 3)

            assert(not pcall(function() return backdrop.Cast end))
            assert(not pcall(function() return backdrop.DashLength end))
            local shadow = glass:AddComponent(Shadow)
            shadow.Blur = 9
            assert(shadow.Blur == 9 and backdrop.Blur == 20, "Blur is each one's own")
            glass:RemoveComponent(Shadow)
            assert(not pcall(function() return shadow.Blur end), "a removed component's handle is dead")
        "#,
        "backdrops",
    );

    let decor_of = |arena: &InstanceArena| {
        let screen = arena
            .iter()
            .find(|node| node.class == ClassId::ScreenGui)
            .map(|node| node.id)
            .unwrap();
        let laid_out = gui::resolve_gui_layout(arena, screen, (640, 360), (0.0, 0.0, 0.0, 0.0));
        let glass = laid_out
            .iter()
            .find(|rect| {
                arena
                    .get(rect.instance_id)
                    .is_some_and(|node| node.name == "Glass")
            })
            .expect("the glass was laid out");
        *glass.component.decor.clone().expect("decor resolved")
    };
    let world = world.borrow();
    let decor = decor_of(world.instances());
    let backdrop = decor
        .backdrop
        .expect("the backdrop resolved onto its parent");
    assert_eq!(backdrop.blur, 20.0);
    assert!((backdrop.saturation - 1.3).abs() < 1e-4);
    assert_eq!(decor.stroke_dash, [4.0, 3.0]);

    let saved = place::save_place(world.instances()).expect("saves");
    let loaded = place::load_place(&saved).expect("loads");
    let reloaded = decor_of(&loaded);
    assert_eq!(
        reloaded.backdrop, decor.backdrop,
        "a backdrop survives a save"
    );
    assert_eq!(reloaded.stroke_dash, [4.0, 3.0], "dashes survive a save");
}

#[test]
fn ui_components_modify_parent() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local frame = Instance.new("Frame", screen)
            frame.Name = "Panel"
            frame.Position = UDim2.new(0, 0, 0, 0)
            frame.Size = UDim2.new(0, 400, 0, 100)

            local aspect = frame:AddComponent(AspectRatio)
            aspect.Ratio = 2
            aspect.DominantAxis = Enum.DominantAxis.Width
            assert(aspect.Ratio == 2)
            assert(aspect.DominantAxis == Enum.DominantAxis.Width)
            assert(aspect.Kind == "AspectRatio", tostring(aspect.Kind))
            assert(aspect.Instance == frame, tostring(aspect.Instance))

            local corner = frame:AddComponent(Corner)
            corner.Radius = UDim.new(0, 12)
            assert(corner.Radius.Offset == 12)
            assert(frame:HasComponent(Corner) and frame:GetComponent(Corner).Radius.Offset == 12)

            local stroke = frame:AddComponent(Stroke)
            stroke.Thickness = 3
            stroke.Color = Color.new(1, 0, 0)
            stroke.Transparency = 0.25
            stroke.Mode = Enum.ApplyStrokeMode.Border
            assert(stroke.Thickness == 3)
            assert(stroke.Color == Color.new(1, 0, 0))
            assert(math.abs(stroke.Transparency - 0.25) < 0.001)
            assert(stroke.Mode == Enum.ApplyStrokeMode.Border)
            assert(stroke.Enabled == true)

            assert(not pcall(function() return Instance.new("UIListLayout") end), "the modifier classes are gone")
            assert(#frame:GetChildren() == 0, "components are not children")
            assert(not pcall(function() frame:AddComponent(Corner) end), "one Corner per element")
            assert(not pcall(function() Object.block():AddComponent(Corner) end), "a Corner goes on a GUI element")

            assert(not pcall(function() return corner.Thickness end))
            assert(not pcall(function() return stroke.Ratio end))
            assert(not pcall(function() stroke.Mode = Enum.Material.Glow end))

            frame.CornerRadius = 6
            assert(frame.CornerRadius == 6)
            "#,
        "ui-components",
    );

    let world = world.borrow();
    let screen = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ScreenGui)
        .map(|node| node.id)
        .unwrap();
    let laid_out =
        gui::resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let panel = laid_out
        .iter()
        .find(|rect| {
            world
                .node(rect.instance_id)
                .is_some_and(|node| node.name == "Panel")
        })
        .expect("the panel was laid out");
    assert!(
        (panel.w - 200.0).abs() < 0.5 && (panel.h - 100.0).abs() < 0.5,
        "AspectRatio gave {}x{}",
        panel.w,
        panel.h
    );
    assert!(
        (panel.component.corner_radius - 12.0).abs() < 0.5,
        "Corner gave a radius of {}",
        panel.component.corner_radius
    );
    assert_eq!(
        panel.component.border_size_pixel, 3,
        "Stroke did not set the border"
    );
    assert_eq!(panel.component.border_color, [1.0, 0.0, 0.0]);
}

#[test]
fn stats_reports_frame_budget() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part.Position = Vector3.new(0, 200, 0)
            part:AddTag("Watched")
            local anchor = Object.block({ Parent = world })
            anchor:RemoveComponent(RigidBody)
            local weld = Instance.new("Weld", anchor)
            weld.Object0 = anchor
            weld.Object1 = part
            "#,
        "stats-setup",
    );
    world.borrow_mut().step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local Stats = game:GetService("Stats")
            local frame = Stats:FindFirstChild("Frame")
            assert(frame ~= nil, "Stats has no Frame group")
            local step = frame:FindFirstChild("Step Time")
            assert(step ~= nil and step:GetValue() > 0, "Step Time read " .. tostring(step and step:GetValue()))
            assert(step:GetValueString():find("ms"), "Step Time should format as ms")
            local fps = frame:FindFirstChild("FPS")
            assert(fps:GetValue() > 30 and fps:GetValue() < 120, "FPS read " .. fps:GetValue())

            local physics = Stats:FindFirstChild("Physics")
            assert(physics:FindFirstChild("Step Time") ~= nil)
            assert(physics:FindFirstChild("Awake Bodies"):GetValue() >= 1)
            assert(physics:FindFirstChild("Constraints"):GetValue() == 1,
                "Constraints read " .. physics:FindFirstChild("Constraints"):GetValue())

            local collections = Stats:FindFirstChild("Collections")
            assert(collections:FindFirstChild("Tagged Instances"):GetValue() == 1)
            "#,
        "stats-check",
    );
}

#[test]
fn proximity_prompts_show_hide_trigger() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.shown, _G.hidden, _G.triggered, _G.serviceShown = 0, 0, 0, 0
            local panel = Object.block({ Parent = world })
            panel.Name = "Panel"
            panel:RemoveComponent(RigidBody)
            panel:GetComponent(Geometry).Size = Vector3.new(4, 6, 1)
            panel.Position = Vector3.new(0, 3, 6)

            local prompt = panel:AddComponent(ProximityPrompt)
            prompt.ActionText = "Use"
            prompt.MaxActivationDistance = 10
            prompt.HoldDuration = 0
            prompt.RequiresLineOfSight = false
            assert(prompt.KeyboardKeyCode == Enum.KeyCode.E)
            assert(prompt.Exclusivity == Enum.ProximityPromptExclusivity.OnePerButton)

            prompt.PromptShown:Connect(function() _G.shown = _G.shown + 1 end)
            prompt.PromptHidden:Connect(function() _G.hidden = _G.hidden + 1 end)
            prompt.Triggered:Connect(function(player)
                _G.triggered = _G.triggered + 1
                _G.triggeredBy = player
            end)

            local service = game:GetService("Prompts")
            assert(service.MaxPromptsVisible == 4)
            assert(service.Enabled == true)
            service.PromptShown:Connect(function(shownPrompt)
                _G.serviceShown = _G.serviceShown + 1
                _G.servicePrompt = shownPrompt
            end)
            "#,
        "prompt-setup",
    );

    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.shown == 0, "shown with no character nearby")"#,
        "prompt-empty",
    );

    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::new(0.0, 0.0, 2.0));
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.shown == 1, "PromptShown fired " .. _G.shown .. " times")
            assert(_G.serviceShown == 1, "the service's PromptShown did not fire")
            assert(_G.servicePrompt ~= nil and _G.servicePrompt.Name == "Panel",
                "the service's PromptShown did not carry the prompt's Object")
            "#,
        "prompt-shown",
    );

    host.dispatch_input(InputEvent {
        input_type: 8,
        state: 0,
        key_code: 101,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.triggered == 1, "Triggered fired " .. _G.triggered .. " times")
            assert(_G.triggeredBy ~= nil, "Triggered did not carry the player")
            "#,
        "prompt-triggered",
    );

    world
        .borrow_mut()
        .move_player_to(1, Vec3::new(0.0, 0.0, -200.0));
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.hidden == 1, "PromptHidden fired " .. _G.hidden .. " times")"#,
        "prompt-hidden",
    );
}

#[test]
fn prompt_visibility_ignores_player_body() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local hatch = Object.block({ Parent = world })
            hatch:RemoveComponent(RigidBody)
            hatch:GetComponent(Geometry).Size = Vector3.new(2, 0.2, 2)
            hatch.Position = Vector3.new(0, -1.5, 0)
            _G.hatch = hatch:AddComponent(ProximityPrompt)
            _G.hatch.MaxActivationDistance = 5
            _G.hatch.RequiresLineOfSight = true
            "#,
        "prompt-hatch",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local shown = game:GetService("Prompts"):GetShown()
            assert(#shown == 1 and shown[1] == _G.hatch.Object, "the player's own body hid the prompt")
            "#,
        "prompt-hatch-shown",
    );
}

#[test]
fn repeated_prompt_hold_preserves_start_time() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part:RemoveComponent(RigidBody)
            part.Position = Vector3.new(0, 1, 1)
            _G.prompt = part:AddComponent(ProximityPrompt)
            _G.prompt.RequiresLineOfSight = false
            _G.prompt.HoldDuration = 0.5
            _G.triggered = 0
            _G.prompt.Triggered:Connect(function() _G.triggered += 1 end)
            "#,
        "prompt-hold",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    host.step(1.0 / 60.0);
    for _ in 0..7 {
        run_checked(
            &host,
            "if _G.triggered == 0 then _G.prompt:InputHoldBegin() end",
            "prompt-hold-begin",
        );
        for _ in 0..6 {
            host.step(1.0 / 60.0);
        }
    }
    run_checked(
        &host,
        r#"assert(_G.triggered == 1, `triggered {_G.triggered} times`)"#,
        "prompt-hold-ended",
    );
}

#[test]
fn prompt_hides_when_removed_or_destroyed() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.objects, _G.hidden, _G.ended = {}, {}, 0
            for i = 1, 2 do
                local object = Object.new({ Parent = world })
                object.Position = Vector3.new(i, 0, 0)
                local prompt = object:AddComponent(ProximityPrompt)
                prompt.RequiresLineOfSight = false
                prompt.HoldDuration = 5
                prompt.TriggerEnded:Connect(function() _G.ended += 1 end)
                _G.objects[i] = object
            end
            game:GetService("Prompts").PromptHidden:Connect(function(object)
                _G.hidden[object] = true
            end)
            "#,
        "prompt-pair",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(#game:GetService("Prompts"):GetShown() == 2)
            local prompt = _G.objects[1]:GetComponent(ProximityPrompt)
            assert(prompt:InputHoldBegin() and not prompt:InputHoldBegin())
            _G.objects[1]:RemoveComponent(ProximityPrompt)
            _G.objects[2]:Destroy()
            "#,
        "prompt-pair-gone",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.hidden[_G.objects[1]], "told of the removed one")
            assert(_G.hidden[_G.objects[2]], "told of the destroyed one")
            assert(_G.ended == 1, `{_G.ended} holds ended`)
            assert(#game:GetService("Prompts"):GetShown() == 0)
            "#,
        "prompt-pair-hidden",
    );
}

#[test]
fn proximity_prompts_respect_line_of_sight_and_cap() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.behindShown = 0
            local target = Object.block({ Parent = world })
            target:RemoveComponent(RigidBody)
            target:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
            target.Position = Vector3.new(0, 2, 8)
            local behind = target:AddComponent(ProximityPrompt)
            behind.MaxActivationDistance = 20
            behind.RequiresLineOfSight = true
            behind.PromptShown:Connect(function() _G.behindShown = _G.behindShown + 1 end)

            local wall = Object.block({ Parent = world })
            wall:RemoveComponent(RigidBody)
            wall:GetComponent(Geometry).Size = Vector3.new(20, 20, 1)
            wall.Position = Vector3.new(0, 2, 4)
            "#,
        "prompt-sight",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::new(0.0, 0.0, 0.0));
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.behindShown == 0, "a prompt behind a wall was shown")"#,
        "prompt-sight-blocked",
    );

    run_checked(
        &host,
        r#"
            for _, child in ipairs(world:GetChildren()) do
                local geometry = child:GetComponent(Geometry)
                if geometry and geometry.Size == Vector3.new(20, 20, 1) then child:Destroy() end
            end
            "#,
        "prompt-sight-clear",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.behindShown == 1, "the prompt stayed hidden with a clear line")"#,
        "prompt-sight-shown",
    );

    run_checked(
        &host,
        r#"
            local service = game:GetService("Prompts")
            service.MaxPromptsVisible = 1
            _G.extra = 0
            for i = 1, 3 do
                local part = Object.block({ Parent = world })
                part:RemoveComponent(RigidBody)
                part.Position = Vector3.new(i * 2, 2, 2)
                local prompt = part:AddComponent(ProximityPrompt)
                prompt.MaxActivationDistance = 20
                prompt.RequiresLineOfSight = false
                prompt.PromptShown:Connect(function() _G.extra = _G.extra + 1 end)
            end
            "#,
        "prompt-cap",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.extra <= 1, "MaxPromptsVisible = 1 showed " .. _G.extra .. " new prompts")
            "#,
        "prompt-cap-check",
    );
}

#[test]
fn player_names_and_lifecycle() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    run_checked(
        &host,
        r#"
            local Players = game:GetService("Players")
            local player = Players:GetPlayers()[1]
            assert(player ~= nil)
            assert(Players:GetPlayerByUserId(player.UserId) == player)
            assert(Players:GetPlayerByUserId(99999) == nil)

            assert(player.DisplayName == player.Name, player.DisplayName)
            player.DisplayName = "Ace"
            assert(player.DisplayName == "Ace" and player.Name ~= "Ace")

            assert(not pcall(function() return player:IsFriendsWith(1) end))
            "#,
        "player-setup",
    );
}

#[test]
fn tween_service_easing_and_damped_follow() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local Tweens = game:GetService("Tweens")
            for _, alpha in ipairs({0, 0.25, 0.5, 0.75, 1}) do
                local value = Tweens:GetValue(alpha, Enum.EasingStyle.Linear, Enum.EasingDirection.In)
                assert(math.abs(value - alpha) < 0.0001, "Linear gave " .. value .. " for " .. alpha)
            end
            for _, style in ipairs({Enum.EasingStyle.Quad, Enum.EasingStyle.Cubic, Enum.EasingStyle.Sine, Enum.EasingStyle.Back}) do
                for _, dir in ipairs({Enum.EasingDirection.In, Enum.EasingDirection.Out, Enum.EasingDirection.InOut}) do
                    assert(math.abs(Tweens:GetValue(0, style, dir)) < 0.0001)
                    assert(math.abs(Tweens:GetValue(1, style, dir) - 1) < 0.0001)
                end
            end
            assert(Tweens:GetValue(0.5, Enum.EasingStyle.Quad, Enum.EasingDirection.In) < 0.5)
            assert(Tweens:GetValue(0.5, Enum.EasingStyle.Quad, Enum.EasingDirection.Out) > 0.5)
            assert(not pcall(function()
                return Tweens:GetValue(0.5, Enum.Material.Glow, Enum.EasingDirection.In)
            end))

            local position, velocity = Vector3.new(0, 0, 0), Vector3.new(0, 0, 0)
            local target = Vector3.new(10, 0, 0)
            for _ = 1, 200 do
                position, velocity = Tweens:SmoothDamp(position, target, velocity, 0.2, nil, 1/60)
                assert(position.X <= 10.0001, "SmoothDamp overshot to " .. position.X)
            end
            assert((position - target).Magnitude < 0.05, "SmoothDamp settled at " .. tostring(position))
            "#,
        "tween-values",
    );
}

#[test]
fn shadowed_property_names() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()

            local surface = Instance.new("SurfaceGui")
            surface.Adornee = part
            assert(surface.Adornee == part, "SurfaceGui.Adornee")

            local uiScale = Instance.new("Frame"):AddComponent(Scale)
            uiScale.Value = 2
            assert(uiScale.Value == 2, "Scale.Value")
            local geometry = part:GetComponent(Geometry)
            -- A primitive has no mesh to scale: the write is refused, not dropped.
            local ok, why = pcall(function() geometry.MeshScale = Vector3.one end)
            assert(not ok and string.find(tostring(why), "form"), "Geometry.MeshScale on a Block: " .. tostring(why))
            geometry.Asset = "asset://meshes/crate.glb"
            geometry.MeshScale = Vector3.new(2, 3, 4)
            assert(geometry.MeshScale == Vector3.new(2, 3, 4), "Geometry.MeshScale")

            local label = Instance.new("TextLabel")
            label.Text = "hello"
            assert(label.Text == "hello", "TextLabel.Text")

            local stroke = Instance.new("Frame"):AddComponent(Stroke)
            stroke.Thickness = 4
            assert(stroke.Thickness == 4, "Stroke.Thickness")
            for _, class in ipairs({"RopeConstraint", "RodConstraint", "SpringConstraint"}) do
                local constraint = Instance.new(class)
                constraint.Thickness = 0.5
                assert(constraint.Thickness == 0.5, class .. ".Thickness")
            end

            local frame = Instance.new("Frame")
            frame.Position = UDim2.new(0.5, 10, 0.5, 20)
            assert(frame.Position.X.Offset == 10, "Frame.Position")
            local attachment = Instance.new("Object")
            attachment.LocalPosition = Vector3.new(1, 2, 3)
            assert(attachment.LocalPosition == Vector3.new(1, 2, 3), "Attachment.Position")
            local align = Instance.new("AlignPosition")
            align.Position = Vector3.new(4, 5, 6)
            assert(align.Position == Vector3.new(4, 5, 6), "AlignPosition.Position")

            frame.Active = true
            assert(frame.Active == true, "Frame.Active")
            local hinge = Instance.new("HingeConstraint")
            assert(hinge.Active == false, "an unattached HingeConstraint is not active")
            assert(not pcall(function() hinge.Active = true end), "Constraint.Active is read-only")

            local screen = Instance.new("ScreenGui")
            screen.Enabled = false
            assert(screen.Enabled == false, "ScreenGui.Enabled")
            local light = Instance.new("PointLight")
            light.Enabled = false
            assert(light.Enabled == false, "PointLight.Enabled")
            hinge.Enabled = false
            assert(hinge.Enabled == false, "HingeConstraint.Enabled")
            local weld = Instance.new("Weld")
            weld.Enabled = false
            assert(weld.Enabled == false, "Weld.Enabled")
            local prompts = game:GetService("Prompts")
            prompts.Enabled = false
            assert(prompts.Enabled == false, "Prompts.Enabled")
            prompts.Enabled = true
            "#,
        "shadowed",
    );
}

#[test]
fn run_service_distinguishes_edit_and_play() {
    use crate::datamodel::{RuntimeContext, SimulationState};

    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local run = game:GetService("Time")
            assert(run.Running, "a live place is running")
            assert(not run.Editing, "and is not being edited")
            assert(not (game:GetService('Network').IsStudio and run.Running), "run mode is a Studio state")
            assert(not game:GetService('Network').IsStudio, "and this is not Studio")
            "#,
        "live",
    );

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Studio));
    let studio = ScriptHost::new(world.clone(), "Studio").unwrap();
    run_checked(
        &studio,
        r#"
            local run = game:GetService("Time")
            assert(game:GetService('Network').IsStudio, "the editor is Studio")
            assert(run.Editing, "and starts in edit mode")
            assert(not (game:GetService('Network').IsStudio and run.Running), "not run mode")
            assert(not run.Running, "and is not simulating")
            "#,
        "editing",
    );

    world
        .borrow_mut()
        .data_model
        .set_simulation(SimulationState::Running);
    run_checked(
        &studio,
        r#"
            local run = game:GetService("Time")
            assert(game:GetService('Network').IsStudio, "still Studio")
            assert((game:GetService('Network').IsStudio and run.Running), "now run mode")
            assert(not run.Editing, "and no longer edit mode")
            assert(run.Running, "and simulating")
            "#,
        "playing",
    );
}

#[test]
fn long_particle_sequences_round_trip() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local numbers, colors = {}, {}
        for i = 0, 256 do
            local t = i / 256
            numbers[i + 1] = NumberSequenceKeypoint.new(t, t * 8, 0)
            colors[i + 1] = ColorSequenceKeypoint.new(t, Color.new(t, 0, 1 - t))
        end
        local n = NumberSequence.new(numbers)
        local c = ColorSequence.new(colors)
        assert(#n.Keypoints == 257 and #c.Keypoints == 257)
        assert(math.abs(n:Evaluate(0.75) - 6) < 0.0001)
        assert(math.abs(c:Evaluate(0.75).R - 0.75) < 0.0001)
        local emitter = Instance.new("ParticleEmitter")
        emitter.SizeSequence = n
        emitter.ColorSequence = c
        assert(#emitter.SizeSequence.Keypoints == 257)
        assert(#emitter.ColorSequence.Keypoints == 257)
        assert(emitter.SizeSequence.Keypoints[257].Value == 8)
        assert(not pcall(function() NumberSequence.new({numbers[1]}) end))
        assert(not pcall(function() ColorSequence.new({colors[2], colors[257]}) end))
    "#,
        "long-particle-sequences",
    );
}

#[test]
fn part_reads_preserve_cache_writes_invalidate() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        readPart = Object.block({ Parent = world })
        readPart.Name = "ReadProbe"
        readPart:RemoveComponent(RigidBody)
    "#,
        "read_setup",
    );
    let id = world
        .borrow()
        .seen()
        .find(|part| part.name == "ReadProbe")
        .unwrap()
        .id;
    let revision = world.borrow().instances().mutation_revision(id);
    let class_revision = world
        .borrow()
        .instances()
        .class_revision(ComponentClass::Object);
    let colliders = world.borrow().primitive_colliders();
    run_checked(
        &host,
        r#"
        for _, name in ipairs({"Name", "ClassName", "Position", "Transform", "Rotation",
            "LocalTransform", "LocalPosition"}) do
            local value = readPart[name]
        end
        local reads = {
            [Geometry] = {"Size", "Shape", "VertexCount"},
            [Renderable] = {"Color", "Material", "Transparency", "Reflectance", "CastShadow"},
            [Collider] = {"Source", "Sensor", "CanQuery", "CanTouch", "Material",
                "CustomPhysicalProperties", "Body"},
        }
        for kind, names in pairs(reads) do
            local handle = readPart:GetComponent(kind)
            for _, name in ipairs(names) do
                local value = handle[name]
            end
        end
        assert(readPart:IsA("Object"))
        assert(not readPart:HasComponent(RigidBody))
        assert(tostring(readPart) == "ReadProbe")
    "#,
        "read_properties",
    );
    assert_eq!(world.borrow().instances().mutation_revision(id), revision);
    assert_eq!(
        world
            .borrow()
            .instances()
            .class_revision(ComponentClass::Object),
        class_revision
    );
    assert!(std::sync::Arc::ptr_eq(
        &colliders,
        &world.borrow().primitive_colliders()
    ));
    run_checked(
        &host,
        "readPart.Position = Vector3.new(25, 10, 0)",
        "write_position",
    );
    assert_ne!(world.borrow().instances().mutation_revision(id), revision);
    let moved = world.borrow().primitive_colliders();
    assert!(!std::sync::Arc::ptr_eq(&colliders, &moved));
    assert_eq!(
        moved
            .iter()
            .find(|c| c.object == Some(id))
            .unwrap()
            .position,
        Vec3::new(25.0, 10.0, 0.0)
    );
    run_checked(
        &host,
        r#"
        readPart:Destroy()
        assert(not pcall(function() return readPart.Position end))
    "#,
        "destroyed_read",
    );
}

#[test]
fn vector3_is_native_vector_with_members() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local a = Vector3.new(1, 2, 3)
            assert(typeof(a) == "Vector3", typeof(a))
            assert(type(a) == "vector", type(a))
            assert(tostring(a) == "1, 2, 3", tostring(a))
            assert(a.X == 1 and a.Y == 2 and a.Z == 3)
            assert(a.x == 1 and a.z == 3, "native vector component access")
            local key = "Z"
            assert(a[key] == 3, "a component by a key that is not a constant")
            assert(a + Vector3.one == Vector3.new(2, 3, 4))
            assert(a - a == Vector3.zero)
            assert(a * 2 == Vector3.new(2, 4, 6) and 2 * a == a * 2)
            assert(a * a == Vector3.new(1, 4, 9))
            assert(a / 2 == Vector3.new(0.5, 1, 1.5))
            assert(-a == Vector3.new(-1, -2, -3))
            assert(Vector3.new(3, 4, 0).Magnitude == 5)
            assert(Vector3.new(0, 0, 2).Unit == Vector3.new(0, 0, 1))
            assert(Vector3.zero.Unit == Vector3.zero)
            assert(a:Dot(Vector3.new(1, 1, 1)) == 6)
            assert(Vector3.new(1, 0, 0):Cross(Vector3.new(0, 1, 0)) == Vector3.new(0, 0, 1))
            assert(Vector3.zero:Lerp(Vector3.new(2, 4, 6), 0.5) == a)
            local seen = {}
            seen[Vector3.new(1, 2, 3)] = true
            assert(seen[a])
            assert(a.Nope == nil, "a member a Vector3 does not have")
            assert(not pcall(function() a.X = 5 end))
            assert(not pcall(function() return a + 1 end))
            assert(Transform.new(Vector3.new(10, 0, 0)) * a == Vector3.new(11, 2, 3))
            assert(Transform.new(Vector3.zero, Vector3.new(0, 0, -5)).LookVector == Vector3.new(0, 0, -1))
            local part = Object.block({ Parent = world })
            part.Position = a
            assert(part.Position == a)
            part:SetAttribute("Where", a)
            assert(part:GetAttribute("Where") == a)
            local ok = pcall(function() part.Position = 5 end)
            assert(not ok, "a number is not a Vector3")
        "#,
        "vector3",
    );
}

#[test]
fn attribute_can_hold_instance() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local storage = game:GetService("Shared")
        local door = Instance.new("Object")
        door.Name = "Door"
        local hinge = Object.block({ Parent = door })
        hinge.Name = "Hinge"
        local key = Object.block({ Parent = storage })
        key.Name = "Key"
        door:SetAttribute("Hinge", hinge)
        door:SetAttribute("Key", key)
        door.Parent = world
        assert(door:GetAttribute("Hinge") == hinge, "an attribute gives back its instance")
        assert(door:GetAttributes().Key == key)

        local copy = door:Clone()
        copy.Name = "Copy"
        copy.Parent = world
        assert(copy:GetAttribute("Hinge") == copy:FindFirstChild("Hinge"), "a copy points at its own part")
        assert(copy:GetAttribute("Key") == key, "and still at what was outside it")

        local gone = Instance.new("Folder", storage)
        door:SetAttribute("Gone", gone)
        gone:Destroy()
        assert(door:GetAttribute("Gone") == nil, "a destroyed instance reads nil")
        "#,
        "instance_attributes",
    );
    let world = world.borrow();
    let arena = world.instances();
    let find = |arena: &InstanceArena, name: &str| {
        arena
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let check = |arena: &InstanceArena, format: &str| {
        let door = find(arena, "Door");
        let hinge = arena
            .find_first_child(door, "Hinge", false)
            .expect("the hinge");
        assert_eq!(
            arena.attribute(door, "Hinge"),
            Some(&Variant::Instance(Some(hinge))),
            "{format}: the attribute points at the loaded hinge"
        );
        let storage = arena
            .iter()
            .find(|node| node.class == ClassId::Shared)
            .map(|node| node.id)
            .expect("Shared");
        assert_eq!(
            arena.attribute(door, "Key"),
            Some(&Variant::Instance(
                arena.find_first_child(storage, "Key", false)
            )),
            "{format}: and at the loaded key"
        );
    };
    check(arena, "live");
    let astx = serialize::load_astx(&serialize::save_astx(arena).unwrap()).unwrap();
    check(&astx, "astx");
    let place = place::load_place(&place::save_place(arena).unwrap()).unwrap();
    check(&place, "place");
}

#[test]
fn proximity_prompts_outside_world_stay_hidden() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.shown, _G.hidden = 0, 0
            local panel = Object.block()
            panel:RemoveComponent(RigidBody)
            panel.Position = Vector3.new(0, 0.84, 1.12)
            local prompt = panel:AddComponent(ProximityPrompt)
            prompt.HoldDuration = 0
            prompt.RequiresLineOfSight = false
            prompt.PromptShown:Connect(function() _G.shown += 1 end)
            prompt.PromptHidden:Connect(function() _G.hidden += 1 end)
            panel.Parent = game:GetService("Server")
            _G.panel = panel
        "#,
        "stored-prompt-setup",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::new(0.0, 0.0, 2.0));
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.shown == 0, "a stored prompt is not shown")
            _G.panel.Parent = world
        "#,
        "stored-prompt",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.shown == 1, "in the world it is")
            _G.panel.Parent = game:GetService("Server")
        "#,
        "placed-prompt",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.hidden == 1, "stored again, it hides")"#,
        "restored-prompt",
    );
}

#[test]
fn recursive_find_first_child_supports_all_instances() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "builderman", Vec3::ZERO);
    host.fire_player_added(7);
    run_internal_checked(
        &host,
        r#"
        local function nest(parent, label)
            local outer = Instance.new("Folder")
            outer.Name = label .. "Outer"
            outer.Parent = parent
            local inner = Instance.new("Folder")
            inner.Name = label .. "Deep"
            inner.Parent = outer
            return inner
        end
        local player = game:GetService("Players"):GetPlayers()[1]
        local bodyModel = player.Controlled
        local receivers = {
            EngineUI = game:GetService("EngineUI"),
            Shared = game:GetService("Shared"),
            Lighting = (world.Environment or Instance.new("Environment", world)),
            world = world,
            Player = player,
            Body = bodyModel,
        }
        for label, receiver in receivers do
            local deep = nest(receiver, label)
            assert(receiver:FindFirstChild(label .. "Deep") == nil, label .. ": not a child")
            assert(
                receiver:FindFirstChild(label .. "Deep", true) == deep,
                label .. ": FindFirstChild(name, true) finds a descendant"
            )
            assert(receiver:FindFirstChild(label .. "Outer") == deep.Parent, label .. ": and a child")
        end
        "#,
        "find-deep",
    );
}

#[test]
fn server_validates_client_prompt_range() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            _G.triggeredBy = nil
            local panel = Object.block({ Parent = world })
            panel.Name = "Panel"
            panel:RemoveComponent(RigidBody)
            panel.Position = Vector3.new(0, 3, 6)
            local prompt = panel:AddComponent(ProximityPrompt)
            prompt.MaxActivationDistance = 10
            prompt.HoldDuration = 0
            prompt.RequiresLineOfSight = false
            prompt.Triggered:Connect(function(player) _G.triggeredBy = player.Name end)
            "#,
        "server-prompt",
    );
    let prompt = {
        let world = world.borrow();
        world
            .instances()
            .find_first_child(world.world_root_id(), "Panel", false)
            .unwrap()
    };
    world
        .borrow_mut()
        .add_player_with_body(1, "near", Vec3::new(0.0, 0.0, 2.0));
    world
        .borrow_mut()
        .add_player_with_body(2, "far", Vec3::new(0.0, 0.0, 80.0));
    host.step(1.0 / 60.0);

    host.request_prompt_hold(prompt, 2, true);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.triggeredBy == nil, tostring(_G.triggeredBy))"#,
        "far",
    );

    host.request_prompt_hold(prompt, 1, true);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.triggeredBy == "near", tostring(_G.triggeredBy))"#,
        "near",
    );
}

#[test]
fn solo_client_script_chats_as_player() {
    let mut world = World::new_with_context(crate::datamodel::RuntimeContext::Server);
    world.add_player_with_body(7, "Ada", Vec3::new(0.0, 0.5, 0.0));
    world.set_local_player_id(Some(7));
    let client = world.data_model.get_service(ClassId::Client).unwrap();
    let id = world.instances_mut().allocate(
        ClassId::Script,
        "SendChat",
        InstanceComponent::Script(crate::instance::ScriptComponent {
            source: r#"
                local players = game:GetService("Players")
                players:Chat("hello")
            "#
            .to_owned(),
            runs_on: crate::side::RUNS_ON_CLIENT,
            ..Default::default()
        }),
    );
    world.instances_mut().set_parent(id, Some(client)).unwrap();
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Solo chat").unwrap();
    host.allow_local_scripts();
    host.step(1.0 / 60.0);
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(host.drain_core_chat_requests(), vec!["hello".to_owned()]);
}

#[test]
fn tween_eases_rider_along_curve() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local road = Instance.new("Object", world)
        road.Name = "Road"
        road:AddComponent(Curve)
        road:SetCurvePoints({ { Position = Vector3.new(0, 0, 0) }, { Position = Vector3.new(20, 0, 0) } })
        local cart = Instance.new("Object", world)
        cart.Name = "Cart"
        cart:AddComponent(FollowCurve, { Curve = road, Playing = false, Distance = 0 })
        game:GetService("Tweens")
            :Create(cart:GetComponent(FollowCurve), TweenInfo.new(1, Enum.EasingStyle.Quad, Enum.EasingDirection.Out), { Distance = 20 })
            :Play()
        "#,
        "tween along",
    );
    for _ in 0..30 {
        host.step(1.0 / 60.0);
        world.borrow_mut().step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local cart = world:FindFirstChild("Cart")
        -- Half the time, Quad Out: three quarters of the way.
        local x = cart.Position.X
        assert(math.abs(x - 15) < 0.6, "eased along the curve: " .. x)
        assert(math.abs(cart:GetComponent(FollowCurve).Distance - x) < 0.6, "Distance is where it is")
        "#,
        "tween along: halfway",
    );
}

#[test]
fn curves_are_sampled_and_edited_from_astra() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local road = Instance.new("Object", world)
        road:AddComponent(Curve)
        road.Position = Vector3.new(0, 10, 0)
        road:SetCurvePoints({
            { Position = Vector3.new(0, 0, 0) },
            { Position = Vector3.new(20, 0, 0), Scale = 3, Data = 4 },
        })
        local points = road:GetCurvePoints()
        assert(#points == 2 and points[2].Position == Vector3.new(20, 0, 0), "points read back")
        assert(points[2].Scale == 3 and points[1].Scale == 1 and points[1].Roll == 0, "defaults filled in")
        assert(math.abs(road:GetCurveLength() - 20) < 0.01, tostring(road:GetCurveLength()))
        local frame, scale, data = road:SampleCurve(5)
        assert((frame.Position - Vector3.new(5, 10, 0)).Magnitude < 0.01, tostring(frame.Position))
        assert((frame.LookVector - Vector3.new(1, 0, 0)).Magnitude < 0.001, "faces along: " .. tostring(frame.LookVector))
        assert(math.abs(scale - 1.5) < 0.01 and math.abs(data - 1) < 0.01, scale .. " " .. data)
        local along, point = road:GetNearestOnCurve(Vector3.new(12, 30, 4))
        assert(math.abs(along - 12) < 0.01 and (point - Vector3.new(12, 10, 0)).Magnitude < 0.01, along .. " " .. tostring(point))
        local ok = pcall(function() road:SetCurvePoints({ { Scale = 2 } }) end)
        assert(not ok, "a point needs a Position")
        local plain = Instance.new("Object", world)
        assert(not pcall(function() plain:GetCurveLength() end), "no Curve, refused")
        "#,
        "curves",
    );
}

#[test]
fn line_points_accept_vectors_or_number_pairs() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local sketch = Instance.new("Frame", screen)
            sketch.Name = "Sketch"
            local line = sketch:AddComponent(Line, { Points = { Vector2.new(1, 2), Vector2.new(30, 40) } })
            assert(#line.Points == 2 and line.Points[2] == Vector2.new(30, 40))
            line.Points = { 0, 0, 10.5, 0, 10.5, 20 }
            assert(#line.Points == 3 and line.Points[3] == Vector2.new(10.5, 20))
            line.Curved = true
            line.Stops = { Color.new(1, 0, 0), Color.new(0, 0, 1) }
            assert(#line.Stops == 2)
            assert(line.Thickness == 2, "a line is 2 pixels thick until told")
            assert(not pcall(function() line.Points = { "a", "b" } end), "points are numbers")
        "#,
        "line-points",
    );
    let world = world.borrow();
    let sketch = world
        .instances()
        .iter()
        .find(|node| node.name == "Sketch")
        .map(|node| node.id)
        .unwrap();
    let line = world
        .instances()
        .gui_components(sketch)
        .and_then(|components| components.get(gui::GuiLayoutKind::Line))
        .expect("the Line is on the frame");
    assert_eq!(
        line.line_points,
        vec![[0.0, 0.0], [10.5, 0.0], [10.5, 20.0]]
    );
    assert!(line.line_curved);
    assert_eq!(line.gradient_stops.len(), 2);
}

#[test]
fn is_destroyed_tracks_destroy() {
    let (_world, host) = super::host();
    run_checked(
        &host,
        r#"
        local folder = Instance.new("Folder")
        folder.Parent = world
        local object = Instance.new("Object")
        object.Parent = folder
        assert(folder:IsDestroyed() == false and object:IsDestroyed() == false)
        folder:Destroy()
        assert(folder:IsDestroyed() == true, "the folder")
        assert(object:IsDestroyed() == true, "what was under it")
        "#,
        "is_destroyed",
    );
}

#[test]
fn new_members_read_and_write() {
    let (_world, host) = super::host();
    run_checked(
        &host,
        r#"
        local pose = Instance.new("Pose")
        assert(pose.Scale == Vector3.new(1, 1, 1), tostring(pose.Scale))
        pose.Scale = Vector3.new(2, 1, 0.5)
        assert(pose.Scale == Vector3.new(2, 1, 0.5))
        local frame = Instance.new("Frame")
        frame.Skew = Vector2.new(0.25, 0)
        assert(frame.Skew == Vector2.new(0.25, 0))
        local emitter = Instance.new("ParticleEmitter")
        emitter.Mesh = "asset://meshes/shell.glb"
        assert(emitter.Mesh == "asset://meshes/shell.glb")
        assert(emitter.CastShadow == true)
        emitter.CastShadow = false
        assert(emitter.CastShadow == false)
        local fog = Object.fogVolume():GetComponent(FogVolume)
        fog.Noise = 0.7
        fog.NoiseScale = 2
        fog.NoiseVelocity = Vector3.new(1, 0, 0)
        assert(math.abs(fog.Noise - 0.7) < 1e-6 and fog.NoiseScale == 2)
        assert(fog.DensityTexture == "")
        fog.DensityTexture = "asset://volumes/smoke.ktx2"
        assert(fog.DensityTexture == "asset://volumes/smoke.ktx2")
        "#,
        "new_members",
    );
}

#[test]
fn module_environment_prefers_replaced_globals() {
    let (_world, host) = host();
    let globals = host.lua.globals();
    globals.raw_set("math", "replaced").unwrap();
    globals.raw_set("StartupProbe", 7).unwrap();
    run_checked(
        &host,
        r#"
            local module = Instance.new("ModuleScript", game:GetService("Shared"))
            module.Source = [[
                local before = StartupProbe
                StartupProbe = 8
                return {
                    math = math,
                    upper = string.upper("a"),
                    script = script,
                    before = before,
                    after = StartupProbe,
                }
            ]]
            local seen = require(module)
            assert(seen.math == "replaced", "the replacement, not what the sandbox froze")
            assert(seen.upper == "A", "an untouched library")
            assert(seen.script == module, "its own script")
            assert(seen.before == 7, "a global added late")
            assert(seen.after == 8, "its environment is writable")
        "#,
        "environment",
    );
    assert_eq!(
        globals.raw_get::<i32>("StartupProbe").unwrap(),
        7,
        "what a module sets stays its own"
    );
}

#[test]
fn held_garbage_is_collected_after_release() {
    let (_world, host) = host();
    host.hold_gc(true);
    run_checked(
        &host,
        r#"
            _G.seen = setmetatable({ {} }, { __mode = "v" })
            for _ = 1, 200000 do local _ = {} end
            assert(_G.seen[1] ~= nil, "held")
        "#,
        "held",
    );
    host.hold_gc(false);
    run_checked(
        &host,
        r#"
            for _ = 1, 2000000 do local _ = {} end
            assert(_G.seen[1] == nil, "collected")
        "#,
        "released",
    );
}
