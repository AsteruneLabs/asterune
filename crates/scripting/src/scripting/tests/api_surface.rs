use glam::Vec3;

use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::input::InputEvent;
use crate::instance::{ClassId, InstanceComponent, ScriptComponent};
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::tests::{host, run_checked, run_internal_checked};
use crate::vr::VrPart;
use crate::world::World;

#[test]
#[cfg(feature = "terrain")]
fn terrain_exists_and_starts_empty() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        assert(terrain ~= nil, "World.Terrain must always exist")
        assert(terrain:IsA("Terrain"), "and be a Terrain")
        assert(terrain:GetHeight(0, 0) == nil, "a fresh place has no ground")
        "#,
        "terrain-present",
    );
}

#[test]
#[cfg(feature = "terrain")]
fn fills_are_sampled_and_copied_back() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        terrain:FillBlock(Transform.new(20, 20, 20), Vector3.new(16, 16, 16), Enum.Material.Rock)
        assert(terrain:GetHeight(20, 20) == 28)
        assert(terrain:GetHeight(40, 20) == nil)
        local distance, normal, material = terrain:Sample(Vector3.new(20, 28.5, 20))
        assert(math.abs(distance - 0.5) < 0.05, distance)
        assert(normal.Y > 0.99, tostring(normal))
        assert(material == Enum.Material.Rock, tostring(material))

        local copy = terrain:CopyRegion(Region3.new(Vector3.new(16, 24, 16), Vector3.new(24, 30, 24)))
        assert(copy.Size == Vector3.new(8, 6, 8), tostring(copy.Size))
        assert(terrain:PasteRegion(copy, Vector3.new(100, 0, 100)))
        assert(math.abs(terrain:GetHeight(104, 104) - 4) < 0.05, terrain:GetHeight(104, 104))
        "#,
        "terrain-fill",
    );
}

#[test]
#[cfg(feature = "terrain")]
fn heights_round_trip_and_holes_stay_open() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local rows = {}
        for z = 0, 8 do
            rows[z + 1] = {}
            for x = 0, 8 do
                rows[z + 1][x + 1] = if x >= 6 and z >= 6 then 0 / 0 else x * 0.5 + z
            end
        end
        terrain:WriteHeights(-4, 2, rows, Enum.Material.Grass)
        local back = terrain:ReadHeights(Region3.new(Vector3.new(-4, 0, 2), Vector3.new(4, 0, 10)))
        assert(#back == 9 and #back[1] == 9)
        assert(back[4][3] == 4, back[4][3])
        assert(back[8][8] ~= back[8][8], "no ground reads as not a number")
        assert(terrain:GetHeight(-2, 5) == 4, terrain:GetHeight(-2, 5))
        assert(terrain:GetHeight(3.5, 9.5) == nil)
        "#,
        "terrain-heights",
    );
}

#[test]
fn terrain_fill_rejects_water_only() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local ok = pcall(function()
            world.Terrain:FillBall(Vector3.new(0, 0, 0), 8, Enum.Material.Water)
        end)
        assert(not ok, "ground was made of water")
        world.Terrain:FillBall(Vector3.new(0, 0, 0), 8, Enum.Material.Glow)
        assert(select(3, world.Terrain:Sample(Vector3.new(0, 8, 0))) == Enum.Material.Glow)
        "#,
        "terrain-material-guard",
    );
}

#[test]
fn get_mouse_returns_connectable_mouse() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "builderman", Vec3::ZERO);
    host.fire_player_added(7);
    run_checked(
        &host,
        r#"
        local player = game.Players:GetPlayers()[1]
        assert(player ~= nil, "the player should have joined")
        local mouse = player:GetMouse()
        assert(mouse ~= nil, "GetMouse returned nothing")
        assert(mouse:IsA("Mouse"), "and it must be a Mouse")
        assert(mouse == player:GetMouse(), "two calls name the same mouse")
        _G.clicks = 0
        mouse.Button1Down:Connect(function() _G.clicks = _G.clicks + 1 end)
        mouse.Icon = "astasset://textures/GunCursor.png"
        assert(mouse.Icon == "astasset://textures/GunCursor.png", "Icon did not stick")
        assert(mouse.Hit ~= nil, "Hit must always be a Transform")
        "#,
        "mouse-basics",
    );

    host.dispatch_input(InputEvent {
        input_type: 0,
        state: 0,
        key_code: 0,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    run_checked(
        &host,
        r#"assert(_G.clicks == 1, "Button1Down fired " .. tostring(_G.clicks) .. " times")"#,
        "mouse-click-assert",
    );
}

#[test]
fn mouse_button_reaches_input_service() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "builderman", Vec3::ZERO);
    host.fire_player_added(7);
    run_checked(
        &host,
        r#"
        _G.began, _G.ended, _G.processed, _G.wheel = 0, 0, 0, 0
        local input = game:GetService("Input")
        input.Began:Connect(function(object, processed)
            if object.UserInputType == Enum.UserInputType.MouseButton1 then
                _G.began += 1
                if processed then _G.processed += 1 end
            end
        end)
        input.Ended:Connect(function(object)
            if object.UserInputType == Enum.UserInputType.MouseButton1 then
                _G.ended += 1
            end
        end)
        input.Changed:Connect(function(object)
            if object.UserInputType == Enum.UserInputType.MouseWheel then
                _G.wheel += 1
            end
        end)
        "#,
        "mouse-input-service",
    );

    let button = |state| InputEvent {
        input_type: 0,
        state,
        key_code: 0,
        position: Vec3::new(640.0, 360.0, 0.0),
        delta: Vec3::ZERO,
    };
    host.dispatch_input(button(0));
    host.dispatch_input(button(2));
    host.dispatch_input_processed(button(0), true);
    host.dispatch_input(InputEvent {
        input_type: 3,
        state: 1,
        key_code: 0,
        position: Vec3::new(640.0, 360.0, 1.0),
        delta: Vec3::new(0.0, 0.0, 1.0),
    });

    run_checked(
        &host,
        r#"
        assert(_G.began == 2, "Began fired " .. _G.began .. " times for a mouse button")
        assert(_G.ended == 1, "Ended fired " .. _G.ended .. " times")
        assert(_G.processed == 1, "exactly one press was marked gameProcessed, got " .. _G.processed)
        assert(_G.wheel == 1, "Changed fired " .. _G.wheel .. " times for the wheel")
        "#,
        "mouse-input-service-assert",
    );
}

#[test]
fn mouse_move_delivered_once() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "builderman", Vec3::ZERO);
    host.fire_player_added(7);
    run_checked(
        &host,
        r#"
        _G.moves, _G.changed, _G.dx, _G.dy = 0, 0, 0, 0
        local mouse = game.Players:GetPlayers()[1]:GetMouse()
        mouse.Move:Connect(function() _G.moves += 1 end)
        game:GetService("Input").Changed:Connect(function(object)
            if object.UserInputType == Enum.UserInputType.MouseMovement then
                _G.changed += 1
                _G.dx, _G.dy = object.Delta.X, object.Delta.Y
                assert(object.UserInputState == Enum.UserInputState.Change,
                    "a move has no begin and no end")
            end
        end)
        "#,
        "mouse-move",
    );

    let viewport = (1280.0, 720.0);
    host.set_mouse_position(7, 400.0, 300.0, viewport.0, viewport.1);
    host.dispatch_input_processed(
        InputEvent {
            input_type: 4,
            state: 1,
            key_code: 0,
            position: Vec3::new(400.0, 300.0, 0.0),
            delta: Vec3::new(12.0, -5.0, 0.0),
        },
        false,
    );

    run_checked(
        &host,
        r#"
        local mouse = game.Players:GetPlayers()[1]:GetMouse()
        assert(_G.moves == 1, "Mouse.Move fired " .. _G.moves .. " times for one move")
        assert(_G.changed == 1, "Changed fired " .. _G.changed .. " times for one move")
        assert(_G.dx == 12 and _G.dy == -5,
            "the move carried a delta of " .. _G.dx .. ", " .. _G.dy)
        assert(mouse.X == 400 and mouse.Y == 300,
            "Mouse is at " .. mouse.X .. ", " .. mouse.Y .. " rather than where the pointer is")
        assert(mouse.ViewSizeX == 1280 and mouse.ViewSizeY == 720,
            "the view size travels with the position")
        "#,
        "mouse-move-assert",
    );

    host.set_mouse_position(7, 400.0, 300.0, viewport.0, viewport.1);
    run_checked(
        &host,
        r#"assert(_G.moves == 1, "a pointer that stayed put fired Move " .. _G.moves .. " times")"#,
        "mouse-still-assert",
    );
}

#[test]
fn mouse_target_filter() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "builderman", Vec3::ZERO);
    host.fire_player_added(7);
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        camera.Transform = Transform.new(0, 0, 40)

        local wall = Object.block()
        wall.Name = "Wall"
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(40, 40, 1)
        wall.Position = Vector3.new(0, 0, 0)
        wall.Parent = world

        local mouse = game.Players:GetPlayers()[1]:GetMouse()
        assert(mouse.Target == wall,
            "the mouse should be aiming at the wall, got " .. tostring(mouse.Target))
        mouse.TargetFilter = wall
        assert(mouse.Target == nil,
            "a filtered part must not be a target, got " .. tostring(mouse.Target))
        "#,
        "mouse-target",
    );
}

#[test]
fn play_on_remove_plays_sound() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local sound = Instance.new("Sound")
        sound.Name = "Bang"
        sound.Asset = "astassetid://1"
        sound.PlayOnRemove = true
        sound.Parent = world
        sound:Destroy()
        "#,
        "play-on-remove",
    );
    host.step_simulation(1.0 / 60.0);
    let playing = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| {
            matches!(&node.component, InstanceComponent::Sound(sound)
                if sound.is_playing && sound.sound_id == "astassetid://1")
        })
        .count();
    assert_eq!(
        playing, 1,
        "destroying a PlayOnRemove sound should leave exactly one playing copy"
    );
}

#[test]
fn player_has_instance_api() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(11, "builderman", Vec3::ZERO);
    host.fire_player_added(11);
    run_checked(
        &host,
        r#"
        local player = game.Players:GetPlayers()[1]
        assert(player:IsA("Player"), "a Player must answer IsA")
        assert(player:IsA("Instance"), "and reach Instance")
        assert(player.Parent == game:GetService("Players"), "a Player is parented to Players")
        assert(player:WaitForChild("UI") ~= nil, "player:WaitForChild must resolve")
        assert(player:FindFirstChild("UI") ~= nil, "and FindFirstChild must too")
        assert(player.UI ~= nil, "a child is addressable by name")
        assert(#player:GetChildren() > 0, "GetChildren must list them")
        assert(player:GetFullName() == "Players.builderman",
            "GetFullName reported " .. player:GetFullName())
        "#,
        "player-instance",
    );
}

#[test]
fn player_from_tree_matches_get_players() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(12, "shedletsky", Vec3::ZERO);
    host.fire_player_added(12);
    run_checked(
        &host,
        r#"
        local players = game:GetService("Players")
        local direct = players:GetPlayers()[1]
        local walked = players:FindFirstChild("shedletsky")
        assert(walked ~= nil, "a Player is a child of Players")
        assert(walked.UserId == direct.UserId, "and is the same player")
        assert(walked.Controlled.Parent == world, "whose body lives in World")
        "#,
        "player-through-tree",
    );
}

#[test]
fn client_scripts_run_with_local_player() {
    let (world, host) = host();
    {
        let mut w = world.borrow_mut();
        let starter = w.data_model.get_service(ClassId::Client).unwrap();
        let script = w.instances_mut().allocate(
            ClassId::Script,
            "Boot",
            InstanceComponent::Script(ScriptComponent {
                source: r#"
                    world:SetAttribute("BootRan", game.Players.LocalPlayer.Name)
                "#
                .to_owned(),
                disabled: false,
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        w.instances_mut().set_parent(script, Some(starter)).unwrap();
    }
    host.allow_local_scripts();
    world
        .borrow_mut()
        .add_player_with_body(14, "player1", Vec3::ZERO);
    host.fire_player_added(14);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        local scripts = game:GetService("Client")
        assert(scripts:FindFirstChild("Boot") ~= nil, "the script stays in Client")
        local marker = world:GetAttribute("BootRan")
        assert(marker ~= nil, "and the copy must run")
        assert(marker == "player1",
            "it runs with a LocalPlayer, got " .. tostring(marker))
        "#,
        "player-scripts",
    );
}

#[test]
fn shared_module_uses_requirer_identity() {
    let (world, host) = host();
    {
        let mut w = world.borrow_mut();
        let module = w.instances_mut().allocate(
            ClassId::ModuleScript,
            "Sides",
            InstanceComponent::Script(ScriptComponent {
                source: r#"
                    local Time = game:GetService("Time")
                    return function()
                        return (game:GetService('Network').IsClient and "client" or "")
                            .. (game:GetService('Network').IsServer and "server" or "")
                    end
                "#
                .to_owned(),
                disabled: false,
                ..Default::default()
            }),
        );
        let replicated = w.data_model.get_service(ClassId::Shared).unwrap();
        w.instances_mut()
            .set_parent(module, Some(replicated))
            .unwrap();

        let record = |name: &str| {
            format!(
                r#"
                local side = require(game.Shared:WaitForChild("Sides"))()
                world:SetAttribute("{name}", side)
                "#
            )
        };
        let server = w.instances_mut().allocate(
            ClassId::Script,
            "ServerSide",
            InstanceComponent::Script(ScriptComponent {
                source: record("FromServer"),
                disabled: false,
                ..Default::default()
            }),
        );
        let server_scripts = w.data_model.get_service(ClassId::Server).unwrap();
        w.instances_mut()
            .set_parent(server, Some(server_scripts))
            .unwrap();

        let starter = w.data_model.get_service(ClassId::Client).unwrap();
        let client = w.instances_mut().allocate(
            ClassId::Script,
            "ClientSide",
            InstanceComponent::Script(ScriptComponent {
                source: record("FromClient"),
                disabled: false,
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        w.instances_mut().set_parent(client, Some(starter)).unwrap();
    }
    host.allow_local_scripts();
    world
        .borrow_mut()
        .add_player_with_body(21, "player1", Vec3::ZERO);
    host.fire_player_added(21);
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local server = world:GetAttribute("FromServer")
        local client = world:GetAttribute("FromClient")
        assert(server ~= nil, "the server Script did not run")
        assert(client ~= nil, "the client Script did not run")
        assert(server == "server", "server saw " .. server)
        assert(client == "client", "client saw " .. client)
        "#,
        "identity",
    );
}

#[test]
fn client_script_in_world_runs() {
    let (world, host) = host();
    {
        let mut w = world.borrow_mut();
        let root = w.world_root_id();
        let script = w.instances_mut().allocate(
            ClassId::Script,
            "Visible",
            InstanceComponent::Script(ScriptComponent {
                source: "local marker = Instance.new('Folder')\n\
                         marker.Name = 'VisibleRan'\n\
                         marker.Parent = world"
                    .to_owned(),
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        w.instances_mut().set_parent(script, Some(root)).unwrap();
    }
    host.allow_local_scripts();
    world
        .borrow_mut()
        .add_player_with_body(14, "player1", Vec3::ZERO);
    host.fire_player_added(14);
    host.step(1.0 / 60.0);
    let world = world.borrow();
    assert!(
        world
            .instances()
            .find_first_child(world.world_root_id(), "VisibleRan", false)
            .is_some()
    );
}

#[test]
fn screen_gui_absolute_size_and_orphan_zero() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local gui = game:GetService("UI")
        local screen = Instance.new("ScreenGui")
        screen.Parent = world

        local size = screen.AbsoluteSize
        assert(size ~= nil, "a ScreenGui has an AbsoluteSize")
        assert(size.X >= 0 and size.Y >= 0, "which is a real Vector2")

        local orphan = Instance.new("Frame")
        assert(orphan.AbsoluteSize.X == 0 and orphan.AbsoluteSize.Y == 0,
            "an unparented GuiObject measures zero rather than erroring")
        assert(orphan.AbsolutePosition.X == 0, "and so does its position")
        assert(orphan.AbsoluteRotation == 0, "and its rotation")
        "#,
        "gui-absolute",
    );
}

#[test]
fn text_properties_size_weight_style() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local label = Instance.new("TextLabel")
        label.Text = "Work at a Pizza Place"

        label.TextSize = 24
        assert(label.TextSize == 24, "TextSize round-trips, got " .. tostring(label.TextSize))
        assert(not pcall(function() return label.FontSize end))
        assert(not pcall(function() return label.Font end))

        label.TextScaled = true
        assert(label.TextScaled == true, "TextScaled round-trips")
        label.RichText = true
        assert(label.RichText == true, "RichText round-trips")
        label.TextTruncate = Enum.TextTruncate.AtEnd
        assert(label.TextTruncate == Enum.TextTruncate.AtEnd, "TextTruncate round-trips")
        label.LineHeight = 1.5
        assert(label.LineHeight == 1.5, "LineHeight round-trips")

        label.TextScaled = false
        label.MaxVisibleGraphemes = 4
        assert(label.ContentText == "Work",
            "ContentText honours MaxVisibleGraphemes, got " .. label.ContentText)
        assert(label.TextBounds.X > 0, "TextBounds measures the text")
        "#,
        "text-surface",
    );
}

#[test]
fn device_services_access() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(16, "player3", Vec3::ZERO);
    host.fire_player_added(16);
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        assert(vr.VREnabled == false, "a desktop session reports no headset")
        assert(vr:GetUserTransform(Enum.UserTransform.Head) ~= nil, "and still answers for a pose")
        assert(vr:GetUserTransformEnabled(Enum.UserTransform.LeftHand) == false, "with nothing tracked")
        vr:SetTouchpadMode(Enum.VRTouchpad.Left, Enum.VRTouchpadMode.Touch)
        assert(vr:GetTouchpadMode(Enum.VRTouchpad.Left) == Enum.VRTouchpadMode.Touch,
            "a touchpad mode round-trips")
        _G.vrHeard = {}
        vr.UserTransformEnabled:Connect(function(part, tracked)
            table.insert(_G.vrHeard, part.Name .. (tracked and ":on" or ":off"))
        end)
        vr.UserTransformChanged:Connect(function(part, pose)
            table.insert(_G.vrHeard, part.Name .. ":" .. tostring(pose.Position.Y))
        end)

        local localization = game:GetService("Localization")
        assert(localization.LocaleId ~= "", "the session has a locale")

        local strings = Instance.new("TranslationTable")
        strings.Name = "Menu"
        strings.Parent = localization
        strings:Set("greeting", { ["en"] = "Welcome back, {name}", ["de-at"] = "Servus, {name}" })
        strings:Set("farewell", "de", "Tschüss")

        local english = localization:TranslatorFor("en")
        assert(english.Locale == "en")
        assert(english:Text("greeting", { name = "Ada" }) == "Welcome back, Ada")
        assert(english:Text("greeting") == "Welcome back, {name}",
            "an unfilled placeholder is left where the mismatch is visible")
        assert(english:Text("SHOP_TITLE") == "SHOP_TITLE", "a missing key reads as itself")
        assert(english:Find("SHOP_TITLE") == nil, "and Find says so")

        local austrian = localization:TranslatorFor("DE-AT")
        assert(austrian:Text("greeting", { name = "Ada" }) == "Servus, Ada")
        assert(austrian:Text("farewell") == "Tschüss", "de-at falls back to de")
        assert(austrian.Locale == "de-at", "a locale is normalised, not stored as typed")
        assert(localization:TranslatorFor("de"):Find("greeting") == nil,
            "but de does not fall forward to de-at")

        assert(#strings:Keys() == 2 and strings:Keys()[1] == "farewell")
        assert(table.concat(strings:Locales(), ",") == "de,de-at,en", table.concat(strings:Locales(), ","))
        assert(strings:Get("farewell", "DE") == "Tschüss", "a locale is matched case-insensitively")
        strings:Remove("farewell")
        assert(strings:Get("farewell", "de") == nil)
        strings:RemoveAll()
        assert(#strings:Keys() == 0)
        strings:Destroy()

        assert(localization.Translator.Locale == localization.LocaleId)

        for _, name in ipairs({"VirtualInputManager", "VirtualUser", "AnalyticsService", "SocialService", "PointsService", "PolicyService", "GameSettings"}) do
            assert(not pcall(function() return game:GetService(name) end), name .. " must not resolve")
            assert(game:FindService(name) == nil,
                "and FindService answers nil rather than raising")
        end
        "#,
        "platform-services",
    );

    host.set_vr_device(Some("Test Headset"));
    host.set_vr_pose(
        VrPart::Head,
        Some((Vec3::new(0.0, 1.5, 0.0), glam::Quat::IDENTITY)),
    );
    host.set_vr_pose(VrPart::Head, None);
    host.set_vr_device(None);
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        assert(vr.VREnabled == false, "unplugging it is unplugging it")
        assert(vr:GetUserTransformEnabled(Enum.UserTransform.Head) == false)
        assert(table.concat(_G.vrHeard, ",") == "Head:on,Head:1.5,Head:off,Head:0",
            table.concat(_G.vrHeard, ","))
        "#,
        "vr-platform",
    );
}

#[test]
fn mouse_hit_ignores_character() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(17, "player4", Vec3::ZERO);
    host.fire_player_added(17);
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        camera.Transform = Transform.new(0, 0, 40)

        local wall = Object.block()
        wall.Name = "Wall"
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(40, 40, 1)
        wall.Position = Vector3.new(0, 0, 0)
        wall.Parent = world

        local mouse = game.Players:GetPlayers()[1]:GetMouse()
        assert(mouse.Target == wall,
            "the ray must pass through the character, got " .. tostring(mouse.Target))
        "#,
        "mouse-through-character",
    );
}

#[test]
fn service_identity_stable() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local storage = game:GetService("Shared")
        local folder = Instance.new("Folder")
        folder.Parent = storage
        assert(folder.Parent == storage,
            "a child's Parent must be the service object itself")
        assert(game:FindFirstChild("Shared") == storage,
            "and so must the one found by walking the DataModel")
        assert(game.Shared == storage, "and the one addressed by name")
        assert(world == game:GetService("World"), "World too")
        "#,
        "service-identity",
    );
}

#[test]
fn post_effect_components_support_enable_toggle() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
        for _, kind in { Blur, ColorCorrection, SunRays, Bloom } do
            local effect = lighting:AddComponent(kind)
            assert(effect.Enabled == true, tostring(kind) .. " must start enabled")
            effect.Enabled = false
            assert(effect.Enabled == false, tostring(kind) .. ".Enabled must round-trip")
        end

        local rays = lighting:GetComponent(SunRays)
        rays.Intensity = 0.5
        rays.Spread = 0.8
        assert(math.abs(rays.Intensity - 0.5) < 0.001, "SunRays.Intensity round-trips")
        assert(math.abs(rays.Spread - 0.8) < 0.001, "SunRays.Spread round-trips")

        local bloom = lighting:GetComponent(Bloom)
        bloom.Threshold = 1.5
        bloom.Size = 32
        bloom.Intensity = 0.9
        assert(math.abs(bloom.Threshold - 1.5) < 0.001, "Bloom.Threshold round-trips")
        assert(math.abs(bloom.Size - 32) < 0.001, "Bloom.Size round-trips")
        "#,
        "post-effects",
    );
}

#[test]
fn transform_transforms_points_and_vectors() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local frame = Transform.new(10, 0, 0)
        local moved = frame:PointToWorldSpace(Vector3.new(1, 2, 3))
        assert((moved - Vector3.new(11, 2, 3)).Magnitude < 0.001, "PointToWorldSpace gave " .. tostring(moved))
        local back = frame:PointToObjectSpace(Vector3.new(11, 2, 3))
        assert((back - Vector3.new(1, 2, 3)).Magnitude < 0.001, "PointToObjectSpace gave " .. tostring(back))
        local vector = frame:VectorToWorldSpace(Vector3.new(0, 0, 1))
        assert((vector - Vector3.new(0, 0, 1)).Magnitude < 0.001,
            "VectorToWorldSpace must not translate, gave " .. tostring(vector))

        assert(frame.Rotation.Position.Magnitude == 0, "Rotation drops the translation")
        local x, y, z = frame:GetComponents()
        assert(x == 10 and y == 0 and z == 0, "GetComponents reports the position first")
        assert(frame:FuzzyEq(Transform.new(10, 0, 0)), "FuzzyEq compares")
        assert(frame.ZVector ~= nil, "the basis columns are readable")
        "#,
        "transform-transforms",
    );
}

#[test]
fn fractional_object_size_is_preserved() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block()
        part:GetComponent(Geometry).Size = Vector3.new(4, 2.4, 4)
        assert(math.abs(part:GetComponent(Geometry).Size.Y - 2.4) < 0.001, "a fractional height survives")
        "#,
        "fractional-size",
    );
}

#[test]
fn script_context_error_fires() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        _G.reported = nil
        game:GetService("Scripts").Error:Connect(function(message, trace, source)
            _G.reported = message
        end)
        "#,
        "error-listener",
    );
    host.run("error('deliberate failure')", "raiser").unwrap();
    let _ = host.drain_logs();
    run_checked(
        &host,
        r#"
        assert(_G.reported ~= nil, "Scripts.Error must fire for a script error")
        assert(string.find(_G.reported, "deliberate failure") ~= nil,
            "and carry the message, got " .. tostring(_G.reported))
        "#,
        "error-assert",
    );
}

#[test]
fn shutdown_hooks_run_on_close() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        _G.closed = 0
        game:BindToClose(function() _G.closed = _G.closed + 1 end)
        game.OnClose = function() _G.closed = _G.closed + 10 end
        "#,
        "close-hooks",
    );
    host.close();
    run_checked(
        &host,
        r#"
        assert(_G.closed == 11,
            "both shutdown hooks must run, got " .. tostring(_G.closed))
        "#,
        "close-assert",
    );
}

#[test]
fn pending_timed_work_reported() {
    let (world, host) = host();
    assert!(
        !host.has_timed_work(),
        "a fresh runtime is waiting on nothing"
    );
    run_checked(&host, "task.spawn(function() task.wait(0.5) end)", "sleep");
    assert!(
        host.has_timed_work(),
        "a task in wait is work the clock owes"
    );
    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    assert!(
        !host.has_timed_work(),
        "and once it has woken there is none"
    );

    world
        .borrow_mut()
        .add_player_with_body(31, "tweened", Vec3::ZERO);
    run_checked(
        &host,
        r#"
        local part = Object.block()
        part.Parent = world
        game:GetService("Tweens"):Create(part:GetComponent(Renderable), TweenInfo.new(0.25), { Transparency = 1 }):Play()
        "#,
        "tween",
    );
    assert!(
        host.has_timed_work(),
        "a tween in flight is work the clock owes"
    );
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    assert!(!host.has_timed_work(), "and a finished tween is not");
}

#[test]
fn player_control_policy_and_identity() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(32, "policy", Vec3::ZERO);
    host.fire_player_added(32);
    run_checked(
        &host,
        r#"
        local player = game.Players:GetPlayers()[1]
        assert(player.LocaleId ~= "", "the player has a locale")
        assert(player:IsGuest() == false, "and this is not a guest session")
        assert(player:GetJoinData().Members ~= nil, "GetJoinData is shaped even with no teleport")
        "#,
        "player-policy",
    );
}

#[test]
fn client_services_available_on_server() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Server));
    let host = ScriptHost::new(world.clone(), "Test").unwrap();
    run_checked(
        &host,
        r#"
        for _, name in ipairs({"UI", "Input"}) do
            assert(game:GetService(name) ~= nil, name .. " must exist on a server")
        end
        assert(not pcall(function() return game:GetService("EngineUI") end),
            "a place script may not reach EngineUI")
        assert(game:FindService("Network") ~= nil, "a place sees the Network")
        assert(game:GetService("Network").IsServer, "a server script is on the server")
        assert(not game:GetService("Network").IsClient, "and not on a client")
        "#,
        "server-services",
    );
    run_internal_checked(
        &host,
        r#"
        assert(game:GetService("Network").Mode == "Offline", "an unconnected server is offline")
        "#,
        "server-services-core",
    );
}

#[test]
fn value_constructors_coerce_arguments() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local fromBoolean = UDim2.new(true, 0, 0, 0)
        assert(fromBoolean.X.Scale == 0, "a boolean is zero, not an error")
        local fromTable = UDim2.new(0, 0, 0, {})
        assert(fromTable.Y.Offset == 0, "and so is anything else that is not a number")
        local fromNil = UDim2.new()
        assert(fromNil.X.Scale == 0 and fromNil.Y.Offset == 0, "as is a missing argument")
        local fromString = UDim2.new("0.5", "10", 0, 0)
        assert(fromString.X.Scale == 0.5 and fromString.X.Offset == 10,
            "a numeric string is parsed, as Lua parses it")
        local extra = UDim2.new(0.5, 10, 0.25, -4, 99)
        assert(extra.X.Scale == 0.5 and extra.Y.Offset == -4, "and extra arguments are ignored")

        local a = UDim2.new(0.5, 10, 0.25, -4)
        assert(a.X.Scale == 0.5 and a.X.Offset == 10, "UDim2.new still builds")
        assert(a.Y.Scale == 0.25 and a.Y.Offset == -4, "on both axes")

        assert(Vector3.new(true, "2", nil).Y == 2, "Vector3 coerces the same way")
        assert(Vector2.new(false, 3).X == 0, "and so does Vector2")
        assert(Color.new("1", nil, nil).R == 1, "and Color")
        assert(UDim.new(nil, "7").Offset == 7, "and UDim")
        assert(Transform.new(true, 2, 3).Y == 2, "and the numeric Transform forms")
        "#,
        "value-coercion",
    );
}

#[test]
fn gui_uses_host_viewport() {
    let (_, host) = host();
    host.set_gui_viewport((1280, 720));
    run_checked(
        &host,
        r#"
        local screen = Instance.new("ScreenGui")
        screen.Parent = world
        local frame = Instance.new("Frame")
        frame.Size = UDim2.new(0.5, 0, 0.25, 0)
        frame.Parent = screen
        assert(math.abs(frame.AbsoluteSize.X - 640) < 1,
            "a half-width frame measures half the viewport, got " .. tostring(frame.AbsoluteSize))
        assert(screen.AbsoluteSize.X == 1280, "and the collector measures the viewport itself")
        "#,
        "gui-viewport",
    );
}

#[test]
fn solo_host_delivers_remotes() {
    let (world, host) = host();
    host.allow_local_scripts();
    world
        .borrow_mut()
        .add_player_with_body(41, "solo", Vec3::ZERO);
    host.fire_player_added(41);
    run_checked(
        &host,
        r#"
        local event = Instance.new("RemoteEvent")
        event.Name = "Probe"
        event.Parent = world
        _G.sawServer = nil
        _G.sawClient = nil
        event.OnServerEvent:Connect(function(player, value)
            _G.sawServer = tostring(player) .. "/" .. tostring(value)
        end)
        event.OnClientEvent:Connect(function(value) _G.sawClient = value end)
        event:FireServer("up")
        event:FireAllClients("down")

        local fn = Instance.new("RemoteFunction")
        fn.Name = "Ask"
        fn.Parent = world
        fn.OnServerInvoke = function(player, question)
            task.wait(0.05)
            return question .. "!", tostring(player)
        end
        "#,
        "solo-remotes-setup",
    );
    for _ in 0..8 {
        host.step_simulation(1.0 / 60.0);
        host.deliver_local_remotes();
    }
    run_checked(
        &host,
        r#"
        assert(_G.sawServer == "solo/up",
            "FireServer must reach OnServerEvent, got " .. tostring(_G.sawServer))
        assert(_G.sawClient == "down",
            "FireAllClients must reach OnClientEvent, got " .. tostring(_G.sawClient))
        _G.answer = nil
        task.spawn(function()
            _G.answer = world.Ask:InvokeServer("pong")
        end)
        "#,
        "solo-remotes-assert",
    );
    for _ in 0..30 {
        host.step_simulation(1.0 / 60.0);
        host.deliver_local_remotes();
    }
    run_checked(
        &host,
        r#"
        assert(_G.answer == "pong!",
            "a yielding OnServerInvoke must answer its caller, got " .. tostring(_G.answer))
        "#,
        "solo-remotes-invoke",
    );
}

#[test]
fn enum_property_accepts_item_name_or_number() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local holder = Object.block()
        holder.Parent = world
        local prompt = holder:AddComponent(ProximityPrompt)

        prompt.Exclusivity = "AlwaysShow"
        assert(prompt.Exclusivity == Enum.ProximityPromptExclusivity.AlwaysShow,
            "a string names the item, got " .. tostring(prompt.Exclusivity))

        prompt.Exclusivity = 1
        assert(prompt.Exclusivity == Enum.ProximityPromptExclusivity.OneGlobally,
            "a number is its value, got " .. tostring(prompt.Exclusivity))

        prompt.Exclusivity = Enum.ProximityPromptExclusivity.OnePerButton
        assert(prompt.Exclusivity == Enum.ProximityPromptExclusivity.OnePerButton,
            "and an EnumItem is itself")

        local ok, err = pcall(function() prompt.Exclusivity = "Nonsense" end)
        assert(not ok, "an unknown name must be refused")
        assert(string.find(tostring(err), "ProximityPromptExclusivity") ~= nil,
            "and the message must name the enum, got " .. tostring(err))
        "#,
        "enum-coercion",
    );
}

#[test]
fn camera_interpolate_fires_finished() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        _G.finished = 0
        camera.InterpolationFinished:Connect(function() _G.finished = _G.finished + 1 end)
        camera.Transform = Transform.new(0, 0, 0)
        camera:Interpolate(Transform.new(0, 100, 0), Transform.new(0, 100, -10), 1)
        "#,
        "camera-interpolate",
    );
    for _ in 0..30 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        assert(camera.Transform.Position.Y > 0, "the camera must have moved")
        assert(camera.Transform.Position.Y < 100, "but not arrived")
        assert(_G.finished == 0, "and must not have reported arriving")
        "#,
        "camera-midway",
    );
    for _ in 0..45 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        assert(math.abs(camera.Transform.Position.Y - 100) < 0.001,
            "the camera must land on its target, at " .. tostring(camera.Transform.Position))
        assert(math.abs(camera.Focus.Position.Y - 100) < 0.001, "and so must the focus")
        assert(_G.finished == 1,
            "InterpolationFinished fires once, got " .. tostring(_G.finished))
        "#,
        "camera-arrived",
    );
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        camera:Interpolate(Transform.new(0, 500, 0), Transform.new(0, 500, -10), 1)
        camera:StopInterpolation()
        "#,
        "camera-stop",
    );
    for _ in 0..90 {
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        assert(_G.finished == 1,
            "a cancelled interpolation must not report finishing, got " .. tostring(_G.finished))
        assert(world.CurrentCamera.Transform.Position.Y < 200, "and must not keep moving")
        "#,
        "camera-stopped",
    );
}

#[test]
fn align_constraint_mode_per_class() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local orientation = Instance.new("AlignOrientation")
        assert(orientation.Mode == Enum.OrientationAlignmentMode.TwoAttachment,
            "AlignOrientation.Mode is readable, got " .. tostring(orientation.Mode))
        orientation.Mode = Enum.OrientationAlignmentMode.OneAttachment
        assert(orientation.Mode == Enum.OrientationAlignmentMode.OneAttachment,
            "and writable — which is what was unreachable")

        local position = Instance.new("AlignPosition")
        position.Mode = Enum.PositionAlignmentMode.TwoAttachment
        assert(position.Mode == Enum.PositionAlignmentMode.TwoAttachment)
        position.Mode = Enum.PositionAlignmentMode.OneAttachment
        assert(position.Mode == Enum.PositionAlignmentMode.OneAttachment)

        assert(not pcall(function()
            orientation.Mode = Enum.PositionAlignmentMode.OneAttachment
        end), "AlignOrientation wants an OrientationAlignmentMode")
        assert(not pcall(function()
            position.Mode = Enum.OrientationAlignmentMode.OneAttachment
        end), "AlignPosition wants a PositionAlignmentMode")
        "#,
        "align-mode",
    );
}

#[test]
fn misspelled_query_option_rejected() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block({ Parent = world })
        part:RemoveComponent(RigidBody)
        part:GetComponent(Geometry).Size = Vector3.new(10, 1, 10)
        part.Position = Vector3.new(0, 0, 0)

        local from = Vector3.new(0, 10, 0)
        local down = Vector3.new(0, -20, 0)
        assert(world:Raycast(from, down) ~= nil, "the ray hits without a filter")
        assert(world:Raycast(from, down, { Exclude = { part } }) == nil,
            "and misses when the part is excluded")

        local ok, message = pcall(function()
            return world:Raycast(from, down, { Exlcude = { part } })
        end)
        assert(not ok, "a typo is refused rather than ignored")
        assert(string.find(tostring(message), "Exlcude", 1, true) ~= nil,
            "and the message names it, got: " .. tostring(message))
        assert(string.find(tostring(message), "Exclude", 1, true) ~= nil,
            "and lists what it does take, got: " .. tostring(message))
        "#,
        "query-option-typo",
    );
}

#[test]
fn reflection_service_reports_containment() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local Reflection = game:GetService("Reflection")

        local ok = Reflection:CanParent("Object", world)
        assert(ok.Allowed and ok.Verdict == "Allowed", "an Object goes in the World")

        local pass = Reflection:CanParent("KeyframeMarker", world)
        assert(not pass.Allowed, "and a KeyframeMarker does not")
        assert(pass.Verdict == "NotItsPlace", "got " .. pass.Verdict)
        assert(pass.Reason == "a KeyframeMarker belongs in Keyframe", "got " .. pass.Reason)
        assert(pass.Belongs[1] == "Keyframe")

        local part = Reflection:CanParent("Object", "Environment")
        assert(part.Allowed, "the engine is not in the tidiness business")
        assert(not part.Advised, "but an Environment holds shader passes and its components")
        assert(part.Advice == "Environment holds only ShaderEffect",
            "got " .. tostring(part.Advice))

        assert(not pass.Allowed and not pass.Advised, "a KeyframeMarker is not merely untidy")

        local wall = Object.block({ Parent = world })
        assert(Reflection:CanParent(Instance.new("PointLight"), wall).Allowed,
            "a light goes on a part")
        assert(not Reflection:CanParent("PointLight", world).Allowed,
            "and not loose in the world")

        local lighting = Reflection:GetAcceptedChildren("Environment", { Creatable = true })
        assert(#lighting > 2 and #lighting < 48, "an Environment takes a short list, got " .. #lighting)
        local names = table.concat(lighting, ",")
        assert(string.find(names, "ShaderEffect", 1, true), "including a shader pass")
        for _, name in lighting do
            assert(name ~= "Object", "and no Objects")
        end
        assert(#Reflection:GetAcceptedChildren("Tweens") == 0, "a leaf takes nothing")

        local info = Reflection:GetClass("SpotLight")
        assert(info.Superclass == "Light" and info.Kind == "Creatable")
        assert(info.Family == "lighting" and info.FamilyLabel == "Lighting")
        assert(info.Parents.Rule == "Under" and info.Parents.Classes[1] == "Object")
        assert(info.Ancestry[1] == "SpotLight" and info.Ancestry[#info.Ancestry] == "Instance")
        assert(Reflection:GetClass("NoSuchClass") == nil, "an unknown name is nil, not an error")

        assert(Reflection:GetHome("Script").Natural == "Server")
        assert(Reflection:GetHome("MaterialVariant").Natural == "Materials")
        assert(Reflection:GetHome("Frame").Natural == nil, "a Frame needs a target")
        assert(#Reflection:GetClasses({ Family = "lighting" }) > 3)
        assert(Reflection:ClassIsA("Object", "Instance"))
        assert(not Reflection:ClassIsA("Folder", "Object"))
        assert(#Reflection:GetFamilies() >= 12, "the drawers a catalog groups by")
        "#,
        "reflection-service",
    );
}
