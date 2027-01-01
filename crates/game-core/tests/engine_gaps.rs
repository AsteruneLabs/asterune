use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::enums::{MOUSE_BEHAVIOR_LOCK_CENTER, PROXIMITY_PROMPT_STYLE_CUSTOM};
use asterune_game_core::input::InputEvent;
use asterune_game_core::{ScriptHost, ScriptLogLevel, World, serialize};
use glam::Vec3;

fn host() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(1, "Player", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Engine gaps").unwrap();
    host.allow_local_scripts();
    (world, host)
}
fn run(host: &ScriptHost, source: &str) {
    host.run(source, "engine-gap-regression").unwrap();
    #[cfg(feature = "navigation")]
    host.finish_navigation();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|l| l.level == ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}
fn core_host() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_standing(1, "Player", Vec3::ZERO);
    let host = ScriptHost::new_client(world.clone(), "Core integration").unwrap();
    (world, host)
}
fn key(code: u32, state: u32) -> InputEvent {
    InputEvent {
        input_type: 8,
        key_code: code,
        state,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    }
}

#[test]
fn child_lookup_over_foreign_property() {
    let (_, host) = host();
    run(
        &host,
        r#"
        local folder = Instance.new("Folder")
        local child = Instance.new("Folder", folder); child.Name="ClassName"
        assert(folder.ClassName == "Folder")
        child.Name="Changed"; assert(folder.Changed.Connect ~= nil)
        local screen=Instance.new("ScreenGui"); screen.DisplayOrder=12
        local order=Instance.new("Folder", screen); order.Name="DisplayOrder"
        assert(screen.DisplayOrder==12)
        for _, class in {"Folder", "Frame", "Object"} do
            local parent = Instance.new(class, world)
            for _, name in {"Round", "Face", "Fill", "Source", "Enabled", "Position", "Layout", "Track"} do
                local child = Instance.new("Folder", parent); child.Name = name
                if (class == "Frame" and (name == "Position" or name == "Layout"))
                    or (class == "Object" and name == "Position") then
                    assert(parent[name] ~= child, "real properties retain precedence")
                else
                    assert(parent[name] == child, class .. "." .. name)
                end
            end
        end
    "#,
    );
}

#[test]
fn values_aliases_tags_viewport() {
    let (_, host) = host();
    run(
        &host,
        r#"
        local color = Color.fromHSV(1/3, 1, 1):Lerp(Color.new(0,0,1), .5)
        assert(math.abs(color.G-.5)<.001 and math.abs(color.B-.5)<.001)
        local frame = Transform.lookAt(Vector3.new(1,2,3), Vector3.new(1,3,3))
        assert(frame.LookVector:Dot(Vector3.new(0,1,0))>.999)
        local part = Object.block({ Parent = world }); part.Position = Vector3.new(30,4,0)
        part:GetComponent(Collider).Massless = true; part:GetComponent(Renderable).CastShadow = false
        assert(part:GetComponent(Collider).Massless and not part:GetComponent(Renderable).CastShadow)
        local tags = game:GetService("Tags")
        assert(not pcall(function() return game:GetService("CollectionService") end), "withdrawn names do not resolve")
        assert(not pcall(function() return game:GetService("UserInputService") end), "withdrawn names do not resolve")
        part:AddTag("enemy"); assert(part:HasTag("enemy"))
        assert(tags:GetTagged("enemy")[1] == part and part:GetTags()[1] == "enemy")
        part:RemoveTag("enemy"); assert(not part:HasTag("enemy"))
        assert(world:OverlapSphere(part.Position, 2)[1] == part)
        local sound = Instance.new("Sound"); sound.Asset = "asterune://sound/character/jump"
        assert(sound.Asset == "asterune://sound/character/jump")
        assert(world.CurrentCamera.ViewportSize.X == 1920)
        assert(game:GetService("Players").LocalPlayer.Controlled ~= nil)
    "#,
    );
    host.set_gui_viewport((800, 600));
    run(
        &host,
        "assert(world.CurrentCamera.ViewportSize.X == 800 and world.CurrentCamera.ViewportSize.Y == 600)",
    );
}

#[test]
fn input_edges_buffered_between_steps() {
    let (_, host) = host();
    run(
        &host,
        r#"
        local input = game:GetService("Input")
        input.MouseBehavior = Enum.MouseBehavior.LockCenter; input.MouseIconEnabled = false
        _G.edges = ""
        input.Began:Connect(function(event, processed)
            assert(event.KeyCode == Enum.KeyCode.R and not processed); _G.edges ..= "B"
        end)
        input.Ended:Connect(function(event) assert(event.KeyCode == Enum.KeyCode.R); _G.edges ..= "E" end)
    "#,
    );
    host.dispatch_input(key(114, 0));
    host.dispatch_input(key(114, 2));
    let mouse = host.world_ref().borrow().input().mouse();
    assert!(mouse.is_locked() && mouse.behavior == MOUSE_BEHAVIOR_LOCK_CENTER);
    assert!(!mouse.icon_enabled);
    run(
        &host,
        "assert(_G.edges == 'BE'); assert(not game:GetService('Input'):IsDown(Enum.KeyCode.R))",
    );
}

#[test]
fn solo_remote_event() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_standing(2, "Other", Vec3::new(10., 0., 0.));
    run(
        &host,
        r#"
        _G.remote = Instance.new("RemoteEvent", game:GetService("Shared"))
        _G.replies = 0
        _G.remote.OnServerEvent:Connect(function(player, value)
            assert(player.UserId == 1 and value.answer == 42 and typeof(value.position) == "Vector3")
            _G.remote:FireClient(player, "reply")
            _G.remote:FireClient(game:GetService("Players"):GetPlayers()[2], "wrong target")
            _G.remote:FireAllClients("broadcast")
        end)
        _G.remote.OnClientEvent:Connect(function(message)
            assert(message == "reply" or message == "broadcast"); _G.replies += 1
        end)
        local client = Instance.new("Script", game:GetService("Players").LocalPlayer.UI)
        client.RunsOn = Enum.RunsOn.Client
        client.Source = [[_G.remote:FireServer({answer=42,position=Vector3.new(1,2,3)})]]
    "#,
    );
    for _ in 0..3 {
        host.step(1. / 60.);
    }
    run(&host, "assert(_G.replies == 2, tostring(_G.replies))");
    assert!(host.drain_remote_messages().is_empty());
}

#[test]
fn screen_inset_and_order_round_trip() {
    use asterune_game_core::gui::resolve_gui_layout;
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let (world, host) = host();
    run(
        &host,
        r#"
        local screen = Instance.new("ScreenGui", world); screen.Name="FullBleed"
        screen.DisplayOrder = 123; screen.IgnoreGuiInset = true
        local frame = Instance.new("Frame",screen); frame.Size=UDim2.fromScale(1,1)
    "#,
    );
    let bytes = serialize::save_astx(world.borrow().instances()).unwrap();
    let arena = serialize::load_astx(&bytes).unwrap();
    let root = arena
        .iter()
        .find(|n| n.name == "FullBleed" && n.class == ClassId::ScreenGui)
        .unwrap();
    let InstanceComponent::GuiLayer(layer) = &root.component else {
        panic!()
    };
    assert!(layer.ignore_gui_inset);
    assert_eq!(layer.display_order, 123);
    let layouts = resolve_gui_layout(&arena, root.id, (800, 600), (0., 40., 0., 0.));
    assert!(!layouts.is_empty());
    run(
        &host,
        "assert(world.FullBleed.Frame.AbsolutePosition.Y == 0)",
    );
}

#[test]
fn prompt_shows_and_hold_triggers_or_cancels() {
    let (_, host) = host();
    run(
        &host,
        r#"
        local part = Object.block({ Parent = world }); part:RemoveComponent(RigidBody); part.Position=Vector3.new(0,0.56,0.84)
        _G.prompt = part:AddComponent(ProximityPrompt)
        _G.prompt.RequiresLineOfSight=false; _G.prompt.HoldDuration=.2
        _G.shown, _G.holds, _G.triggered = 0, 0, 0
        _G.prompt.PromptShown:Connect(function() _G.shown+=1 end)
        _G.prompt.PromptButtonHoldBegan:Connect(function() _G.holds+=1 end)
        _G.prompt.Triggered:Connect(function(player) assert(player.UserId==1); _G.triggered+=1 end)
    "#,
    );
    host.step(1. / 60.);
    run(
        &host,
        "assert(_G.shown==1, 'a nearby prompt is shown once')",
    );
    host.dispatch_input(key(101, 0));
    host.step(0.1);
    host.dispatch_input(key(101, 2));
    host.step(0.2);
    run(
        &host,
        "assert(_G.holds==1 and _G.triggered==0, 'early release cancels')",
    );
    host.dispatch_input(key(101, 0));
    host.step(0.21);
    host.dispatch_input(key(101, 2));
    run(&host, "assert(_G.triggered==1, tostring(_G.triggered))");
}

#[test]
fn custom_prompt_signals() {
    let (world, host) = host();
    run(
        &host,
        r#"
        local part = Object.block({ Parent = world }); part:RemoveComponent(RigidBody); part.Position=Vector3.new(0,0.56,0.84)
        local prompt = part:AddComponent(ProximityPrompt)
        prompt.RequiresLineOfSight=false; prompt.HoldDuration=0
        assert(prompt.Style == Enum.ProximityPromptStyle.Default, 'the client draws it unless asked not to')
        prompt.Style = Enum.ProximityPromptStyle.Custom
        assert(prompt.Style == Enum.ProximityPromptStyle.Custom)
        _G.triggered = 0
        prompt.Triggered:Connect(function() _G.triggered+=1 end)
    "#,
    );
    host.step(1. / 60.);
    host.dispatch_input(key(101, 0));
    host.step(1. / 60.);
    host.dispatch_input(key(101, 2));
    run(
        &host,
        "assert(_G.triggered==1, 'a custom prompt still fires')",
    );

    use asterune_game_core::instance::InstanceComponent;
    let bytes = serialize::save_astx(world.borrow().instances()).unwrap();
    let arena = serialize::load_astx(&bytes).unwrap();
    let stored = arena
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Object(object) => {
                object.proximity_prompt().map(|prompt| prompt.style)
            }
            _ => None,
        })
        .expect("the prompt is in the place");
    assert_eq!(stored, PROXIMITY_PROMPT_STYLE_CUSTOM);
}

#[test]
fn set_core_dispatches_to_handler() {
    let (_, host) = core_host();
    run_internal(
        &host,
        r#"
        _G.notice=nil
        local script = Instance.new("Script",game:GetService("EngineUI"))
        script.RunsOn = Enum.RunsOn.Client
        script.Source=[[game:GetService("UI"):RegisterSetCore("SendNotification", function(value) _G.notice=value.Text end)]]
    "#,
    );
    host.step(1. / 60.);
    run_internal(
        &host,
        r#"game:GetService("UI"):SetCore("SendNotification",{Text="Test notice"}); assert(_G.notice=="Test notice")"#,
    );
}

#[test]
fn get_core_handlers_retain_core_permissions() {
    let (world, host) = core_host();
    run_internal(
        &host,
        r#"
        local script = Instance.new("Script",game:GetService("EngineUI"))
        script.RunsOn = Enum.RunsOn.Client
        script.Source=[[
            local gui = game:GetService("UI")
            gui:RegisterGetCore("Probe", function() return {answer=42} end)
            gui:RegisterSetCore("Probe", function(value) gui:SetCoreSetting("probe", value) end)
        ]]
    "#,
    );
    host.step(1. / 60.);
    host.run(
        r#"
        local gui = game:GetService("UI")
        assert(gui:GetCore("Probe").answer==42)
        gui:SetCore("Probe", 3)
        assert(not pcall(function() gui:RegisterGetCore("Mine", function() end) end))
        assert(not pcall(function() gui:SetCoreSetting("probe", 4) end))
        assert(not pcall(function() gui:GetCore("Nobody") end))
    "#,
        "get-core-regression",
    )
    .unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|l| l.level == ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let settings = world.borrow_mut().take_core_settings();
    assert_eq!(settings.len(), 1);
    assert_eq!(settings[0].name, "probe");
}

#[test]
fn offline_local_scripts_can_request_leave() {
    let (world, host) = host();
    host.set_local_player_id(1);
    run(
        &host,
        r#"
        assert(not pcall(function()
            game:GetService("UI"):RequestCoreAction("LeaveGame")
        end), "a server script may not")
        local client = Instance.new("Script", game:GetService("Players").LocalPlayer.UI)
        client.RunsOn = Enum.RunsOn.Client
        client.Source = [[game:GetService("UI"):RequestCoreAction("LeaveGame")]]
    "#,
    );
    for _ in 0..3 {
        host.step(1. / 60.);
    }
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|l| l.level == ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(world.borrow_mut().take_core_actions().len(), 1);
}

#[test]
fn window_resize_reaches_camera_viewport_size() {
    let (_, host) = host();
    host.set_gui_viewport((1280, 720));
    host.step(1. / 60.);
    run(
        &host,
        r#"
        _G.sizes = {}
        local camera = world.CurrentCamera
        camera:GetPropertyChangedSignal("ViewportSize"):Connect(function()
            table.insert(_G.sizes, camera.ViewportSize)
        end)
    "#,
    );
    host.set_gui_viewport((1920, 1080));
    host.step(1. / 60.);
    run(
        &host,
        r#"
        assert(#_G.sizes == 1, `heard {#_G.sizes} resizes`)
        assert(_G.sizes[1] == Vector2.new(1920, 1080), tostring(_G.sizes[1]))
    "#,
    );
}

fn run_internal(host: &ScriptHost, source: &str) {
    host.run_internal(source, "core-gap-regression").unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|l| l.level == ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[cfg(feature = "navigation")]
#[test]
fn navigation_avoids_thin_walls_and_ignores_sensors() {
    let (world, host) = host();
    world.borrow_mut().add_floor();
    run(
        &host,
        r#"
        local wall=Object.block({ Parent = world }); wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(.1,14,60); wall.Position=Vector3.new(40,5,0)
        local path=game:GetService("Navigation"):CreatePath({AgentRadius=.1})
        path:ComputeAsync(Vector3.new(33,0,0),Vector3.new(47,0,0))
        assert(path.Status==Enum.PathStatus.Success,tostring(path.Status))
        local detour=false
        for _,point in path:GetWaypoints() do if math.abs(point.Position.Z)>30 then detour=true end end
        assert(detour,"thin wall must not disappear between cell centers")
        wall:GetComponent(Collider).Sensor = true
        path:ComputeAsync(Vector3.new(33,0,0), Vector3.new(47,0,0))
        assert(path.Status == Enum.PathStatus.Success)
        for _, point in path:GetWaypoints() do
            assert(math.abs(point.Position.Z) < 3, "a sensor is not an obstacle")
        end
    "#,
    );
}

#[test]
fn massless_parts_fall() {
    let (world, host) = host();
    run(
        &host,
        r#"
        _G.root=Object.block({ Parent = world }); _G.root:GetComponent(Geometry).Size=Vector3.new(0.56,0.56,0.56); _G.root.Position=Vector3.new(11.2,8.4,0)
        _G.child=Object.block({ Parent = world }); _G.child:GetComponent(Geometry).Size = Vector3.new(0.28,0.28,0.28); _G.child.Position=Vector3.new(11.76,8.4,0); _G.child:GetComponent(Collider).Massless = true
        local weld=Instance.new("Weld",_G.root); weld.Object0=_G.root; weld.Object1=_G.child
        _G.loose=Object.block({ Parent = world }); _G.loose.Position=Vector3.new(16.8,8.4,0); _G.loose:GetComponent(Collider).Massless = true
    "#,
    );
    for _ in 0..80 {
        world.borrow_mut().step(1. / 240.);
    }
    run(
        &host,
        r#"
        assert(_G.root.Position.Y<8.12, 'root falls with a massless welded child')
        assert(_G.child.Position.Y<8.12, 'child follows root')
        assert(math.abs((_G.child.Position-_G.root.Position).Magnitude-0.56)<.028, 'weld stays intact')
        assert(_G.loose.Position.Y<8.12, 'standalone massless part retains finite inertia')
    "#,
    );
}

#[test]
fn focus_loss_releases_mouse_buttons() {
    let (_, host) = host();
    run(
        &host,
        r#"
        _G.released=0
        game:GetService("Input").Ended:Connect(function(input)
            if input.UserInputType==Enum.UserInputType.MouseButton1 then _G.released+=1 end
        end)
    "#,
    );
    host.dispatch_input(InputEvent {
        input_type: 0,
        state: 0,
        key_code: 0,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    host.release_all_inputs();
    host.release_all_inputs();
    run(&host, "assert(_G.released==1)");
}
