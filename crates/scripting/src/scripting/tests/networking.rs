use super::{run_checked, world_attribute};
use glam::{Quat, Vec3};

use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::input::InputEvent;
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId, ScriptComponent};
use crate::reflection::Variant;
use crate::scripting::context::PendingRequestKind;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::tests::{floored_host, host};
use crate::session::HttpResponse;
use crate::session::{NetworkConnectionStats, NetworkMode, NetworkRuntimeStats, PlaceDescriptor};
use crate::world::World;

#[test]
fn remote_function_gating() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local rf = Instance.new("RemoteFunction")
            rf.Name = "Rf"
            rf.Parent = world
            local ok, err = pcall(function() return rf:InvokeServer(1) end)
            assert(not ok and string.find(tostring(err), "client") ~= nil, "InvokeServer is client-only")
            assert(rf.Name == "Rf", "field getters still resolve")
            assert(rf:IsA("RemoteFunction"), "methods still resolve")
            assert(not pcall(function() return rf.TotallyNotAField end), "unknown fields still error")

            world:SetAttribute("InvokeGatingComplete", true)
            "#,
        "invoke-gating",
    );
    let w = world.borrow();
    let complete =
        world_attribute(&w, "InvokeGatingComplete").expect("gating script runs to completion");
    assert!(
        matches!(Some(&complete), Some(Variant::Bool(true))),
        "gating completion marker should be true"
    );
}

#[test]
fn tween_interpolates_and_completes() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            part = Object.block({ Parent = world })
            part.Name = "Fader"
            part:GetComponent(Renderable).Transparency = 0
            local ts = game:GetService("Tweens")
            local info = TweenInfo.new(1.0, Enum.EasingStyle.Linear, Enum.EasingDirection.Out)
            local tween = ts:Create(part:GetComponent(Renderable), info, { Transparency = 1 })
            tween.Completed:Connect(function()
                world:SetAttribute("FadeDone", true)
            end)
            tween:Play()
            "#,
        "tween-time",
    );

    let transparency = |world: &WorldRef| -> f32 {
        let w = world.borrow();
        w.instances()
            .iter()
            .find(|node| node.name == "Fader")
            .and_then(|n| match &n.component {
                InstanceComponent::Object(o) => o.renderable.as_ref().map(|r| r.transparency),
                _ => None,
            })
            .expect("Fader part exists")
    };
    let fade_done =
        |world: &WorldRef| -> bool { world_attribute(&world.borrow(), "FadeDone").is_some() };

    assert!(transparency(&world) < 1e-6, "tween must not snap on Play");

    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    let mid = transparency(&world);
    assert!((mid - 0.5).abs() < 0.05, "linear tween ~halfway, got {mid}");
    assert!(!fade_done(&world), "Completed must not fire mid-tween");

    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    assert!(
        (transparency(&world) - 1.0).abs() < 1e-6,
        "tween settles exactly on the goal"
    );
    assert!(fade_done(&world), "Completed fires when the tween finishes");
}

#[test]
fn tween_gui_properties() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", world)
            local label = Instance.new("TextLabel", screen)
            label.Name = "AnimatedControl"
            label.BackgroundColor = Color.fromRGB(20, 40, 60)
            label.BorderColor = Color.fromRGB(40, 60, 80)
            label.TextColor = Color.fromRGB(200, 210, 220)
            label.BackgroundTransparency = 0
            label.TextTransparency = 0
            label.Rotation = 0
            label.CornerRadius = 4
            game:GetService("Tweens"):Create(
                label,
                TweenInfo.new(1, Enum.EasingStyle.Linear, Enum.EasingDirection.Out),
                {
                    BackgroundColor = Color.fromRGB(120, 140, 160),
                    BorderColor = Color.fromRGB(140, 160, 180),
                    TextColor = Color.fromRGB(100, 110, 120),
                    BackgroundTransparency = 0.8,
                    TextTransparency = 0.4,
                    Rotation = 90,
                    CornerRadius = 16,
                }
            ):Play()
            "#,
        "gui-motion",
    );

    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    {
        let world = world.borrow();
        let node = world
            .instances()
            .iter()
            .find(|node| node.name == "AnimatedControl")
            .unwrap();
        let InstanceComponent::GuiObject(gui) = &node.component else {
            panic!("animated control must be GUI")
        };
        assert!((gui.background_transparency - 0.4).abs() < 0.05);
        assert!((gui.text.as_ref().unwrap().text_transparency - 0.2).abs() < 0.05);
        assert!((gui.rotation_degrees - 45.0).abs() < 3.0);
        assert!((gui.corner_radius - 10.0).abs() < 0.5);
        assert!((gui.background_color[0] - 70.0 / 255.0).abs() < 0.03);
    }

    for _ in 0..35 {
        host.step(1.0 / 60.0);
    }
    let world = world.borrow();
    let node = world
        .instances()
        .iter()
        .find(|node| node.name == "AnimatedControl")
        .unwrap();
    let InstanceComponent::GuiObject(gui) = &node.component else {
        panic!("animated control must be GUI")
    };
    assert_eq!(
        gui.background_color,
        [120.0 / 255.0, 140.0 / 255.0, 160.0 / 255.0]
    );
    assert_eq!(
        gui.border_color,
        [140.0 / 255.0, 160.0 / 255.0, 180.0 / 255.0]
    );
    assert_eq!(
        gui.text.as_ref().unwrap().text_color,
        [100.0 / 255.0, 110.0 / 255.0, 120.0 / 255.0]
    );
    assert!((gui.background_transparency - 0.8).abs() < f32::EPSILON);
    assert!((gui.text.as_ref().unwrap().text_transparency - 0.4).abs() < f32::EPSILON);
    assert!((gui.rotation_degrees - 90.0).abs() < f32::EPSILON);
    assert!((gui.corner_radius - 16.0).abs() < f32::EPSILON);
}

#[test]
fn tween_delay_and_reverse() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            part = Object.block({ Parent = world })
            part.Name = "Bouncer"
            part:GetComponent(Renderable).Transparency = 0
            local ts = game:GetService("Tweens")
            local info = TweenInfo.new(0.5, Enum.EasingStyle.Linear, Enum.EasingDirection.Out, 0, true, 0.2)
            local tween = ts:Create(part:GetComponent(Renderable), info, { Transparency = 1 })
            tween.Completed:Connect(function()
                world:SetAttribute("BounceDone", true)
            end)
            tween:Play()
            "#,
        "tween-reverse",
    );

    let transparency = |world: &WorldRef| -> f32 {
        let w = world.borrow();
        w.instances()
            .iter()
            .find(|node| node.name == "Bouncer")
            .and_then(|n| match &n.component {
                InstanceComponent::Object(o) => o.renderable.as_ref().map(|r| r.transparency),
                _ => None,
            })
            .expect("Bouncer part exists")
    };

    for _ in 0..6 {
        host.step(1.0 / 60.0);
    }
    assert!(transparency(&world) < 1e-6, "delay holds the start value");

    for _ in 0..36 {
        host.step(1.0 / 60.0);
    }
    assert!(
        transparency(&world) > 0.9,
        "forward leg reaches the goal before reversing, got {}",
        transparency(&world)
    );

    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    assert!(
        transparency(&world) < 1e-6,
        "reverse leg returns to the start, got {}",
        transparency(&world)
    );
    assert!(
        world_attribute(&world.borrow(), "BounceDone").is_some(),
        "Completed fires after the reverse leg"
    );
}

#[test]
fn consuming_context_processes_keys() {
    let (world, host) = host();
    world.borrow_mut().set_input_assets(
        crate::input_actions::InputAssets::from_json(
            r#"{ "actions": { "Jump": { "type": "Button" } },
                 "contexts": { "Game": { "default": true, "consume": true,
                     "mappings": [{ "action": "Jump", "input": "Key.Space" }] } } }"#,
            None,
            "t",
        )
        .unwrap(),
    );
    run_checked(
        &host,
        r#"
            local Input = game:GetService("Input")
            world:SetAttribute("InputLog", "")
            Input.Began:Connect(function(input, gameProcessed)
                world:SetAttribute("InputLog", world:GetAttribute("InputLog")
                    .. "|" .. input.KeyCode.Name .. ":" .. tostring(gameProcessed))
            end)
            "#,
        "input-binding-setup",
    );
    let keyboard_begin = |key_code: u32| InputEvent {
        input_type: 8,
        state: 0,
        key_code,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    };
    assert!(
        host.dispatch_input(keyboard_begin(32)),
        "Space is the context's"
    );
    assert!(!host.dispatch_input(keyboard_begin(102)), "F is no one's");
    world.borrow_mut().remove_input_context("Game");
    assert!(
        !host.dispatch_input(keyboard_begin(32)),
        "the context is off"
    );
    let log = match world_attribute(&world.borrow(), "InputLog") {
        Some(Variant::String(value)) => value,
        other => panic!("{other:?}"),
    };
    assert_eq!(log, "|Space:true|F:false|Space:false");
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "no script errors logged: {logs:?}");
}

#[test]
fn input_polling_reflects_state() {
    let (_world, host) = host();

    let key_event = |key_code: u32, state: u32| InputEvent {
        input_type: 8,
        state,
        key_code,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    };
    let mouse_move = InputEvent {
        input_type: 4,
        state: 1,
        key_code: 0,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    };

    run_checked(
        &host,
        r#"
            local Input = game:GetService("Input")
            assert(#Input:GetPressed() == 0, "no keys pressed initially")
            assert(not Input:IsDown(Enum.KeyCode.Space), "Space not down initially")
            assert(Input.LastDevice == Enum.UserInputType.None, "nothing used yet")
            assert(#Input:GetConnectedGamepads() == 0, "no pads connected")
            assert(not pcall(function() return game:GetService("GamepadService") end))
            assert(not pcall(function() return game:GetService("HapticService") end))
            assert(not pcall(function() return game:GetService("TouchInputService") end))
            "#,
        "input-initial",
    );

    host.dispatch_input(key_event(32, 0));
    host.dispatch_input(key_event(97, 0));
    run_checked(
        &host,
        r#"
            local Input = game:GetService("Input")
            assert(Input:IsDown(Enum.KeyCode.Space), "Space down")
            assert(Input:IsDown(Enum.KeyCode.A), "A down")
            assert(not Input:IsDown(Enum.KeyCode.F), "F not down")
            local pressed = Input:GetPressed()
            assert(#pressed == 2, "two keys pressed")
            assert(pressed[1].KeyCode == Enum.KeyCode.Space, "first is Space")
            assert(pressed[1].UserInputType == Enum.UserInputType.Keyboard, "keyboard type")
            assert(pressed[2].KeyCode == Enum.KeyCode.A, "second is A")
            assert(Input.LastDevice == Enum.UserInputType.Keyboard, "last device is the keyboard")

            local devices = Input:GetDevices()
            assert(#devices == 2, "keyboard and mouse")
            assert(devices[1] == Enum.UserInputType.Keyboard)
            assert(devices[2] == Enum.UserInputType.MouseMovement)
            "#,
        "input-pressed",
    );

    host.dispatch_input(key_event(32, 2));
    host.dispatch_input(mouse_move);
    run_checked(
        &host,
        r#"
            local Input = game:GetService("Input")
            assert(not Input:IsDown(Enum.KeyCode.Space), "Space released")
            assert(Input:IsDown(Enum.KeyCode.A), "A still down")
            assert(#Input:GetPressed() == 1, "one key still pressed")
            assert(Input.LastDevice == Enum.UserInputType.MouseMovement, "last device is the mouse")
            "#,
        "input-released",
    );

    let logs = host.drain_logs();
    assert!(logs.is_empty(), "no script errors logged: {logs:?}");
}

#[cfg(feature = "navigation")]
#[test]
fn pathfinding_avoids_obstacles() {
    let (_world, host) = floored_host();
    run_checked(
        &host,
        r#"
            local Navigation = game:GetService("Navigation")
            world:SetAttribute("PathLog", "")

            local path = Navigation:CreatePath()
            path:ComputeAsync(Vector3.new(-8, 0, 0), Vector3.new(8, 0, 0))
            assert(path.Status == Enum.PathStatus.Success, "clear path succeeds")
            local straight = path:GetWaypoints()
            assert(#straight == 2, "clear path is two waypoints")
            assert(straight[1].Position == Vector3.new(-8, 0, 0), "starts at start")
            assert(straight[2].Position == Vector3.new(8, 0, 0), "ends at finish")

            local wall = Object.block({ Parent = world })
            wall:RemoveComponent(RigidBody)
            wall.Position = Vector3.new(0, 4, 0)
            wall:GetComponent(Geometry).Size = Vector3.new(2, 8, 8)

            path:ComputeAsync(Vector3.new(-8, 0, 0), Vector3.new(8, 0, 0))
            assert(path.Status == Enum.PathStatus.Success, "detour succeeds")
            local bent = path:GetWaypoints()
            assert(#bent >= 3, "detour has an interior corner")
            assert(bent[1].Position == Vector3.new(-8, 0, 0), "detour starts at start")
            assert(bent[#bent].Position == Vector3.new(8, 0, 0), "detour ends at finish")
            for _, wp in ipairs(bent) do
                local inside = math.abs(wp.Position.X) <= 1 and math.abs(wp.Position.Z) <= 4
                assert(not inside, "waypoint avoids the wall")
            end
            world:SetAttribute("PathLog", "detour=" .. tostring(#bent))

            local block = Object.block({ Parent = world })
            block:RemoveComponent(RigidBody)
            block.Position = Vector3.new(24, 4, 0)
            block:GetComponent(Geometry).Size = Vector3.new(8, 8, 8)
            path:ComputeAsync(Vector3.new(-8, 0, 0), Vector3.new(24, 0, 0))
            assert(path.Status == Enum.PathStatus.FailFinishNotEmpty, "blocked goal fails")
            assert(#path:GetWaypoints() == 0, "failed path has no waypoints")
            "#,
        "pathfinding-astar",
    );
    host.finish_navigation();

    let path_log = match world_attribute(&_world.borrow(), "PathLog") {
        Some(Variant::String(value)) => Some(value),
        _ => None,
    }
    .unwrap_or_default();
    assert!(path_log.starts_with("detour="), "detour ran: {path_log}");
    assert!(host.drain_logs().is_empty(), "no script errors logged");
}

#[test]
fn http_service_yields_and_completes_requests() {
    let (world, host) = host();
    let string_value = |name: &str| -> Option<String> {
        match world_attribute(&world.borrow(), name) {
            Some(Variant::String(value)) => Some(value),
            _ => None,
        }
    };

    run_checked(
        &host,
        r#"
            local Http = game:GetService("Http")
            local ok, err = pcall(function() return Http:Request({ Url = "https://example.com" }) end)
            world:SetAttribute("DisabledErr", (not ok) and tostring(err) or "no error")
            "#,
        "http-disabled",
    );
    assert!(
        string_value("DisabledErr")
            .unwrap()
            .contains("Http requests are not enabled"),
        "a disabled request raises rather than queueing"
    );
    assert!(
        crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut()).is_empty(),
        "disabled makes no request"
    );

    run_checked(
        &host,
        r#"
            local Http = game:GetService("Http")
            Http.HttpEnabled = true
            local guid = Http:GenerateGUID(false)
            local wrapped = Http:GenerateGUID(true)
            local encoded = Http:UrlEncode("a b&c=d")
            world:SetAttribute("HttpMeta", encoded .. "|" .. tostring(#guid) .. "|" .. wrapped:sub(1,1) .. wrapped:sub(-1))

            local res = Http:Request({ Url = "https://example.com/data" })
            world:SetAttribute("GetResult", tostring(res.Success) .. ":" .. tostring(res.StatusCode) .. ":" .. res.Body)
            "#,
        "http-get",
    );

    assert_eq!(
        string_value("HttpMeta").unwrap(),
        "a%20b%26c%3Dd|36|{}",
        "UrlEncode + GUID length (36) + curly-brace wrapping"
    );

    assert!(
        string_value("GetResult").is_none(),
        "Request yields, no result yet"
    );
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    assert_eq!(requests.len(), 1, "one queued request");
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].url, "https://example.com/data");
    let call_id = requests[0].call_id;

    complete_http(
        &host,
        call_id,
        Ok(HttpResponse {
            status_code: 200,
            status_message: "OK".to_owned(),
            headers: vec![("Content-Type".to_owned(), "text/plain".to_owned())],
            body: "hello world".to_owned(),
        }),
    );
    assert_eq!(
        string_value("GetResult").as_deref(),
        Some("true:200:hello world"),
        "a completed request resumes with the whole response"
    );

    run_checked(
        &host,
        r#"
            local Http = game:GetService("Http")
            local res = Http:Request({ Url = "https://example.com/api", Method = "POST", Body = "{}" })
            world:SetAttribute("ReqResult", tostring(res.Success) .. ":" .. tostring(res.StatusCode) .. ":" .. res.Body)
            "#,
        "http-request",
    );
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    complete_http(
        &host,
        requests[0].call_id,
        Ok(HttpResponse {
            status_code: 404,
            status_message: "Not Found".to_owned(),
            headers: vec![],
            body: "missing".to_owned(),
        }),
    );
    assert_eq!(
        string_value("ReqResult").as_deref(),
        Some("false:404:missing"),
        "a 404 comes back as Success=false rather than raising"
    );

    assert!(host.drain_logs().is_empty(), "no script errors logged");
}

#[test]
fn unanswered_request_fails_at_deadline() {
    let (world, host) = host();
    let string_value = |name: &str| -> Option<String> {
        match world_attribute(&world.borrow(), name) {
            Some(Variant::String(value)) => Some(value),
            _ => None,
        }
    };
    run_checked(
        &host,
        r#"
            local Http = game:GetService("Http")
            Http.HttpEnabled = true
            local ok, answer = pcall(function()
                return Http:Request({ Url = "https://example.com/slow" })
            end)
            world:SetAttribute("Slow", if ok then "answered" else tostring(answer))
            "#,
        "http-slow",
    );
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    assert_eq!(requests.len(), 1);
    let deadline = PendingRequestKind::Http.deadline_seconds();
    let mut elapsed = 0.0;
    while elapsed + 1.0 < deadline {
        host.step(1.0);
        elapsed += 1.0;
    }
    assert!(
        string_value("Slow").is_none(),
        "still parked just short of the deadline"
    );
    assert_eq!(host.ctx.pending_http.borrow().len(), 1);
    host.step(1.0);
    host.step(1.0);
    let answer = string_value("Slow").expect("resumed at the deadline");
    assert!(answer.contains("timed out"), "{answer}");
    assert!(host.ctx.pending_http.borrow().is_empty(), "and forgotten");
    assert!(host.ctx.scheduler.borrow().request_deadlines.is_empty());
    complete_http(
        &host,
        requests[0].call_id,
        Ok(HttpResponse {
            status_code: 200,
            status_message: "OK".to_owned(),
            headers: vec![],
            body: "late".to_owned(),
        }),
    );
    assert!(string_value("Slow").unwrap().contains("timed out"));

    run_checked(
        &host,
        r#"
            local Http = game:GetService("Http")
            local res = Http:Request({ Url = "https://example.com/fast" })
            world:SetAttribute("Fast", tostring(res.Success) .. ":" .. res.Body)
            "#,
        "http-fast",
    );
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    complete_http(
        &host,
        requests[0].call_id,
        Ok(HttpResponse {
            status_code: 200,
            status_message: "OK".to_owned(),
            headers: vec![],
            body: "quick".to_owned(),
        }),
    );
    assert_eq!(string_value("Fast").as_deref(), Some("true:quick"));
    for _ in 0..(deadline as usize + 2) {
        host.step(1.0);
    }
    assert_eq!(
        string_value("Fast").as_deref(),
        Some("true:quick"),
        "not resumed a second time"
    );
    assert!(host.ctx.scheduler.borrow().request_deadlines.is_empty());
}

#[test]
fn core_script_http_allowed_place_denied() {
    let (world, host) = host();
    let string_value = |name: &str| -> Option<String> {
        match world_attribute(&world.borrow(), name) {
            Some(Variant::String(value)) => Some(value),
            _ => None,
        }
    };
    let probe = r#"
            local Http = game:GetService("Http")
            local ok, answer = pcall(function()
                return Http:Request({ Url = "https://asterune.test/api/avatar/wearing/2" })
            end)
            world:SetAttribute(NAME, if ok then tostring(answer.StatusCode) .. ":" .. answer.Body else tostring(answer))
        "#;

    host.run_internal(&probe.replace("NAME", r#""CoreRequest""#), "http-core")
        .unwrap();
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    assert_eq!(
        requests.len(),
        1,
        "the interface's own request is not gated on a game's setting"
    );
    assert_eq!(
        requests[0].url,
        "https://asterune.test/api/avatar/wearing/2"
    );
    assert!(
        string_value("CoreRequest").is_none(),
        "and it is still parked on the answer"
    );
    complete_http(
        &host,
        requests[0].call_id,
        Ok(HttpResponse {
            status_code: 200,
            status_message: "OK".to_owned(),
            headers: Vec::new(),
            body: "worn".to_owned(),
        }),
    );
    assert_eq!(
        string_value("CoreRequest").as_deref(),
        Some("200:worn"),
        "the whole answer comes back to the interface"
    );

    host.run(&probe.replace("NAME", r#""PlaceRequest""#), "http-place")
        .unwrap();
    assert!(
        string_value("PlaceRequest")
            .unwrap()
            .contains("not enabled"),
        "a place's own script is still gated on the setting it never turned on"
    );
    assert!(
        crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut()).is_empty(),
        "and its request never reached the outbox"
    );
}

#[test]
fn material_asset_is_kept_per_part() {
    use crate::materials::{
        MapKind, MaterialAttribution, MaterialDefinition, MaterialLibrary, MaterialManifest,
    };

    let pack = |id: &str, materials: &[&str], license: &str| MaterialManifest {
        id: id.into(),
        name: id.into(),
        description: String::new(),
        attribution: MaterialAttribution {
            author: "test".into(),
            license: license.into(),
            ..Default::default()
        },
        layer_size: 512,
        mip_levels: 10,
        format: Default::default(),
        materials: materials
            .iter()
            .map(|name| {
                let mut entry = MaterialDefinition::new(*name);
                entry.maps = vec![MapKind::Color];
                entry
            })
            .collect(),
    };

    let (world, host) = host();
    world
        .borrow_mut()
        .set_material_library(MaterialLibrary::new(
            Some(pack("materials", &["Brick", "Metal"], "CC0-1.0")),
            vec![pack("asset://Materials/Tiles", &["Tiles"], "CC-BY-4.0")],
        ));

    run_checked(
        &host,
        r#"
            local Materials = game:GetService("Materials")
            assert(Materials.Count == 3)
            assert(Materials:GetCredits()[2].License == "CC-BY-4.0", "credits travel with a pack")

            local wall = Object.block({ Parent = world })
            local look = wall:GetComponent(Renderable)
            look.Material = Enum.Material.Brick
            assert(look.MaterialAsset == "", "a part starts with the built-in look")
            look.MaterialAsset = "asset://Materials/Tiles"
            assert(look.MaterialAsset == "asset://Materials/Tiles")
            assert(look.Material == Enum.Material.Brick, "the asset leaves the material alone")
            look.MaterialAsset = "asset://Materials/Atlantis"
            assert(look.MaterialAsset == "asset://Materials/Atlantis", "a missing asset's name is kept")
            assert(not Materials:HasPictures(Enum.Material.Wood, look.MaterialAsset))
        "#,
        "materials",
    );
}

#[test]
fn place_service_reads_game_and_teleports() {
    let (world, host) = host();
    host.world_ref().borrow_mut().places_mut().set_game(
        vec![
            PlaceDescriptor {
                key: "lobby".into(),
                place_id: 11,
                name: "Lobby".into(),
                summary: "Where a party is assembled.".into(),
                tags: vec!["lobby".into()],
                meta: serde_json::json!({}),
            },
            PlaceDescriptor {
                key: "glacier".into(),
                place_id: 22,
                name: "Glacier".into(),
                summary: "Above the ice.".into(),
                tags: vec!["map".into()],
                meta: serde_json::json!({ "chapter": 1 }),
            },
        ],
        "lobby",
    );

    run_checked(
        &host,
        r#"
            local Places = game:GetService("Scenes")

            assert(Places.Current.Key == "lobby", "Current is where we are")
            assert(Places.Current.Name == "Lobby")
            assert(#Places.All == 2, "All is the game")
            assert(Places.Arrival == nil, "nothing sent us here")
            assert(Places.Origin == nil)
            assert(Places:Find("nowhere") == nil, "a place that is not there is nil")

            local maps = Places:Tagged("map")
            assert(#maps == 1 and maps[1].Key == "glacier", "tagged is the query a menu wants")
            assert(maps[1].Meta.chapter == 1, "a place carries the game's own vocabulary")

            local left = ""
            Places.Leaving:Connect(function(destination)
                left = destination.Key
            end)

            assert(Places:Go(maps[1], { startingRound = 5 }) == true)
            assert(left == "glacier", "Leaving fires in the place that is ending")
            assert(Places:Go("lobby") == false, "already here")
            assert(not pcall(function() Places:Go("atlantis") end), "a typo is an error, not a no-op")

            world:SetAttribute("PlaceResult", Places.Current.Key .. "|" .. left .. "|" .. maps[1].Summary)
            "#,
        "places",
    );

    let result = match world_attribute(&world.borrow(), "PlaceResult") {
        Some(Variant::String(value)) => Some(value),
        _ => None,
    }
    .expect("PlaceResult exists");
    assert_eq!(result, "lobby|glacier|Above the ice.");

    let intents = host.world_ref().borrow_mut().places_mut().take_requests();
    assert_eq!(intents.len(), 1, "one move, whatever else was asked for");
    assert_eq!(intents[0].place_id, 22);
    assert_eq!(intents[0].place_key, "glacier");
    assert!(
        intents[0].players.is_empty(),
        "a place change takes everyone; the server is what moves"
    );
    assert!(
        intents[0]
            .data_json
            .as_deref()
            .unwrap()
            .contains("\"startingRound\":5")
    );

    let arrived_world = WorldRef::new(World::new());
    let arrived = ScriptHost::new(arrived_world.clone(), "Test").unwrap();
    arrived.world_ref().borrow_mut().places_mut().set_game(
        vec![
            PlaceDescriptor {
                key: "lobby".into(),
                place_id: 11,
                name: "Lobby".into(),
                summary: String::new(),
                tags: vec![],
                meta: serde_json::json!({}),
            },
            PlaceDescriptor {
                key: "glacier".into(),
                place_id: 22,
                name: "Glacier".into(),
                summary: String::new(),
                tags: vec![],
                meta: serde_json::json!({}),
            },
        ],
        "glacier",
    );
    arrived.world_ref().borrow_mut().places_mut().set_arrival(
        Some("lobby".into()),
        Some(r#"{"startingRound":5}"#.into()),
        None,
    );
    arrived
        .run(
            r#"
            local Places = game:GetService("Scenes")
            assert(Places.Current.Key == "glacier")
            assert(Places.Arrival.startingRound == 5, "the arrival is a table, already here")
            assert(Places.Origin.Key == "lobby", "and it knows where it came from")
            assert(Places:Back({ score = 900 }) == true)
            "#,
            "arrival",
        )
        .unwrap();
    let back = arrived
        .world_ref()
        .borrow_mut()
        .places_mut()
        .take_requests();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].place_key, "lobby");
}

#[test]
fn place_service_send_reserve_and_spawn() {
    let (_world, host) = host();
    host.world_ref().borrow_mut().places_mut().set_game(
        vec![
            PlaceDescriptor {
                key: "lobby".into(),
                place_id: 11,
                name: "Lobby".into(),
                summary: String::new(),
                tags: vec![],
                meta: serde_json::json!({}),
            },
            PlaceDescriptor {
                key: "glacier".into(),
                place_id: 22,
                name: "Glacier".into(),
                summary: String::new(),
                tags: vec![],
                meta: serde_json::json!({}),
            },
        ],
        "lobby",
    );
    host.world_ref()
        .borrow_mut()
        .places_mut()
        .set_arrival(None, None, Some("north-gate".into()));
    run_checked(
        &host,
        r#"
            local Players = game:GetService("Players")
            local a = Players:CreateLocalPlayer(7, "Voyager")
            local b = Players:CreateLocalPlayer(8, "Second")
            local Places = game:GetService("Scenes")

            assert(Places.Spawn == "north-gate", "the spawn we were sent to")
            assert(Places.Session.Private == false and Places.Session.Code == nil, "a public session")
            assert(Places.Session.Place.Key == "lobby")

            local reserved = "code-1"
            Places:Send({ a, b }, "glacier", { round = 2 }, { session = reserved, spawn = "arena" })
            Places:Send(a, Places:Find("glacier"), nil, { session = reserved })
            assert(not pcall(function() Places:Send({}, "glacier") end), "Send names somebody")
            assert(not pcall(function() Places:Send(a, "glacier", nil, { session = {} }) end), "a table with no Code is not a session")
            assert(not pcall(function() Places:Go("glacier", nil, "north") end), "options are a table")
            assert(Places:Go("lobby") == false)
            assert(Places:Go("lobby", nil, { session = "code-1" }) == true)
            "#,
        "sessions",
    );
    assert!(host.drain_logs().is_empty(), "no script errors logged");

    let moves = host.world_ref().borrow_mut().places_mut().take_requests();
    assert_eq!(moves.len(), 3);
    assert_eq!(moves[0].players, vec![7, 8]);
    assert_eq!(moves[0].place_key, "glacier");
    assert_eq!(moves[0].session.as_deref(), Some("code-1"));
    assert_eq!(moves[0].spawn.as_deref(), Some("arena"));
    assert!(
        moves[0]
            .data_json
            .as_deref()
            .unwrap()
            .contains("\"round\":2")
    );
    assert_eq!(moves[1].players, vec![7]);
    assert_eq!(moves[1].session.as_deref(), Some("code-1"));
    assert!(moves[1].spawn.is_none() && moves[1].data_json.is_none());
    assert!(moves[2].players.is_empty(), "Go moves the server");
    assert_eq!(moves[2].place_key, "lobby");
    assert_eq!(moves[2].session.as_deref(), Some("code-1"));

    assert!(host.drain_logs().is_empty());
}

#[test]
fn animate_script_runs_as_local_script() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(42, "Animator", Vec3::ZERO);
    let model = world.borrow().player_body(42).unwrap();
    let animate = world.borrow_mut().instances_mut().allocate(
        ClassId::Script,
        "Animate",
        InstanceComponent::Script(ScriptComponent {
            source: include_str!("Animate.astra").to_owned(),
            disabled: false,
            runs_on: crate::side::RUNS_ON_CLIENT,
            ..Default::default()
        }),
    );
    let play_emote = world.borrow_mut().instances_mut().allocate(
        ClassId::BindableFunction,
        "PlayEmote",
        InstanceComponent::None,
    );
    world
        .borrow_mut()
        .instances_mut()
        .set_parent(play_emote, Some(animate))
        .unwrap();
    world
        .borrow_mut()
        .instances_mut()
        .set_parent(animate, Some(model))
        .unwrap();

    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    let errors = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "Animate script errors: {errors:?}");
}

#[test]
fn walk_animation_cycles_joints() {
    fn clone_subtree(
        src: &InstanceArena,
        src_id: InstanceId,
        world: &mut World,
        parent: Option<InstanceId>,
    ) -> Option<InstanceId> {
        let node = src.get(src_id)?;
        let id =
            world
                .instances_mut()
                .allocate(node.class, node.name.clone(), node.component.clone());
        world.instances_mut().set_parent(id, parent).ok()?;
        for child in src.children(src_id) {
            clone_subtree(src, child, world, Some(id))?;
        }
        Some(id)
    }

    let (world, host) = host();
    {
        use crate::scene::live::SceneSource;
        let clips = crate::scene::live::BundledScenes
            .read("@asterune/character:Animations")
            .expect("the character package's clips");
        let (arena, root) = (
            &clips.arena,
            clips
                .arena
                .find_first_child(clips.root, "walk", false)
                .expect("walk"),
        );
        let mut w = world.borrow_mut();
        let seq = clone_subtree(arena, root, &mut w, None).expect("clone sequence");
        let provider = w
            .data_model
            .get_service(ClassId::Animations)
            .expect("Animations");
        if let Some(node) = w.node_mut(provider)
            && let InstanceComponent::Animations(p) = &mut node.component
        {
            p.clips.insert("clip://character/walk".to_owned(), seq);
        }
    }
    world.borrow_mut().add_player_with_body(42, "A", Vec3::ZERO);
    run_checked(
        &host,
        r#"
            local character
            for _, c in ipairs(world:GetChildren()) do
                if c:FindFirstChild("Torso") then character = c end
            end
            local torso = character.Torso
            local hum = character:GetComponent(Animator)
            local anim = Instance.new("Animation")
            anim.AnimationId = "clip://character/walk"
            local track = hum:LoadAnimation(anim)
            track:Play()
            assert(track.Length > 0.1, "walk sequence must have a non-zero length")
            "#,
        "drive",
    );

    let shoulder_rotation = || {
        let w = world.borrow();
        let model = w.player_body(42).unwrap();
        let joint = w
            .instances()
            .find_first_child(model, "Right Shoulder", true)
            .unwrap();
        match &w.node(joint).unwrap().component {
            InstanceComponent::Joint(j) => j.transform_rotation,
            _ => panic!("Right Shoulder is not a joint"),
        }
    };

    for _ in 0..6 {
        host.step(1.0 / 60.0);
    }
    let early = shoulder_rotation();
    for _ in 0..18 {
        host.step(1.0 / 60.0);
    }
    let later = shoulder_rotation();

    let errors = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "animation drive errors: {errors:?}");
    assert_ne!(
        early,
        Quat::IDENTITY,
        "shoulder should be posed by the walk animation"
    );
    assert!(
        early.angle_between(later) > 0.01,
        "shoulder pose must change over time (early={early:?} later={later:?})"
    );
}

const MARKER_LOCAL_SCRIPT: &str = r#"
        world:SetAttribute("ClientScriptRan", false)
    "#;

fn add_marker_local_script(world: &WorldRef) {
    world
        .borrow_mut()
        .add_player_with_body(1, "Marked", glam::Vec3::new(0.0, 5.0, 0.0));
    let mut w = world.borrow_mut();
    let character = w.player_body(1).expect("the character spawned");
    let script = w.instances_mut().allocate(
        ClassId::Script,
        "Marker",
        InstanceComponent::Script(ScriptComponent {
            source: MARKER_LOCAL_SCRIPT.to_owned(),
            disabled: false,
            runs_on: crate::side::RUNS_ON_CLIENT,
            ..Default::default()
        }),
    );
    w.instances_mut()
        .set_parent(script, Some(character))
        .unwrap();
}

fn local_script_ran(world: &WorldRef) -> bool {
    world_attribute(&world.borrow(), "ClientScriptRan").is_some()
}

#[test]
fn server_skips_local_scripts() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Test").unwrap();
    add_marker_local_script(&world);
    host.step(1.0 / 60.0);
    assert!(
        !local_script_ran(&world),
        "a dedicated server must leave client scripts to clients"
    );
}

#[test]
fn client_host_auto_starts_local_scripts() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world.clone(), "Test").unwrap();
    add_marker_local_script(&world);
    host.step(1.0 / 60.0);
    assert!(
        local_script_ran(&world),
        "a client host must run its client scripts (this drives character animation)"
    );
}

#[test]
fn solo_runs_local_scripts() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Test").unwrap();
    host.allow_local_scripts();
    add_marker_local_script(&world);
    host.step(1.0 / 60.0);
    assert!(
        local_script_ran(&world),
        "an offline solo host must animate its own character via client scripts"
    );
}

#[test]
fn network_ownership_is_server_controlled() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "network ownership").unwrap();
    host.run_internal(
            r#"
            local part = Object.block()
            part.Name = "Crate"
            if not part:HasComponent(RigidBody) then part:AddComponent(RigidBody) end
            part.Parent = world

            assert(part:GetComponent(RigidBody):GetNetworkOwner() == nil, "an unclaimed part belongs to the server")
            assert(part:GetComponent(RigidBody):GetNetworkOwnershipAuto(), "and is picked up automatically")

            local ok, message = pcall(function() part:GetComponent(RigidBody):SetNetworkOwner(4242) end)
            assert(not ok and string.find(tostring(message), "not in this session"), tostring(message))

            part:GetComponent(RigidBody):SetNetworkOwner(nil)
            assert(part:GetComponent(RigidBody):GetNetworkOwner() == nil)
            assert(not part:GetComponent(RigidBody):GetNetworkOwnershipAuto(), "SetNetworkOwner is a decision, not a hint")

            part:GetComponent(RigidBody):SetNetworkOwnershipAuto()
            assert(part:GetComponent(RigidBody):GetNetworkOwnershipAuto())
            "#,
            "network_ownership_server",
        )
        .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));

    let client_world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let client = ScriptHost::new_client(client_world, "client ownership").unwrap();
    client
            .run_internal(
                r#"
                local part = Object.block()
                part.Parent = world
                assert(part:GetComponent(RigidBody):GetNetworkOwner() == nil, "a client may read it")
                local ok, message = pcall(function() part:GetComponent(RigidBody):SetNetworkOwner(nil) end)
                assert(not ok and string.find(tostring(message), "server%-only"), tostring(message))
                local ok2, message2 = pcall(function() part:GetComponent(RigidBody):SetNetworkOwnershipAuto() end)
                assert(not ok2 and string.find(tostring(message2), "server%-only"), tostring(message2))
                "#,
                "network_ownership_client",
            )
            .unwrap();
    let errors: Vec<String> = client
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn network_services_publish_connection_stats() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "network stats").unwrap();
    host.set_network_stats(NetworkRuntimeStats {
        port: 53640,
        connections: vec![NetworkConnectionStats {
            peer: "127.0.0.1:50000".into(),
            player_id: Some(42),
            bytes_sent: 1_500,
            bytes_received: 750,
            ping_ms: 31.5,
            packet_loss_percent: 0.25,
            jitter_ms: 4.0,
            retransmission_percent: 0.5,
        }],
        mode: NetworkMode::DedicatedServer,
        transport: "direct-udp".into(),
        server_time: 12.5,
        connected: true,
    });
    host.run_internal(
        r#"
            local server = game:GetService("Network")
            assert(server.Port == 53640)
            assert(server.ClientCount == 1 and server:GetClientCount() == 1)
            assert(server.SentBytes == 1500 and server.ReceivedBytes == 750)
            local peers = server:GetConnections()
            assert(#peers == 1 and peers[1].PlayerId == 42)
            assert(peers[1].Peer == "127.0.0.1:50000")
            assert(peers[1].Ping == 31.5 and peers[1].PacketLoss == 0.25)
            assert(peers[1].Jitter == 4.0 and peers[1].Retransmissions == 0.5)
            local stats = server:GetStats()
            assert(stats.Connected and stats.ClientCount == 1)

            local net = game:GetService("Network")
            assert(net.Mode == "DedicatedServer", net.Mode)
            assert(net.Transport == "direct-udp")
            assert(net.Connected and net.ServerTime == 12.5)
            assert(net.ClientCount == 1 and net:GetClientCount() == 1)
            local public = net:GetStats()
            assert(public.Mode == "DedicatedServer")
            assert(public.Jitter == 4.0 and public.Retransmissions == 0.5)
            assert(public.ServerTime == 12.5 and public.Transport == "direct-udp")
            assert(net.ServerTickRate == 60 and public.ServerTickRate == 60)
            assert(net:GetConnectionQuality() == "Excellent", net:GetConnectionQuality())
            assert(net:GetConnectionQuality(42) == "Excellent")
            assert(net:GetConnectionQuality(999) == nil, "a player who is not here has no link")
            assert(true, "SI-B17 complete")
            "#,
        "si_b17_marker",
    )
    .unwrap();
    assert!(
        host.drain_logs()
            .iter()
            .all(|log| log.level != ScriptLogLevel::Error)
    );

    let client_world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let client = ScriptHost::new_client(client_world, "network client stats").unwrap();
    client.set_network_stats(NetworkRuntimeStats {
        port: 0,
        connections: vec![NetworkConnectionStats {
            peer: "game-server".into(),
            player_id: None,
            bytes_sent: 9,
            bytes_received: 12,
            ping_ms: 18.0,
            packet_loss_percent: 0.0,
            jitter_ms: 2.0,
            retransmission_percent: 0.0,
        }],
        mode: NetworkMode::Client,
        transport: "direct-udp".into(),
        server_time: 3.25,
        connected: true,
    });
    client
        .run_internal(
            r#"
                local network = game:GetService("Network")
                assert(network.Connected and network.Ping == 18)
                assert(network.SentBytes == 9 and network.ReceivedBytes == 12)
                assert(network:GetStats().Connected)
                assert(#network:GetConnections() == 1)

                local net = game:GetService("Network")
                assert(net.Mode == "Client" and net.ServerTime == 3.25)
                assert(net:GetConnectionQuality() == "Excellent")
                local ok, message = pcall(function() return net:GetConnectionQuality({}) end)
                assert(not ok and string.find(tostring(message), "Player"), tostring(message))
                "#,
            "si_b17_client_marker",
        )
        .unwrap();
    assert!(
        client
            .drain_logs()
            .iter()
            .all(|log| log.level != ScriptLogLevel::Error)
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
fn simulation_settings_validate_atomic_updates() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "simulation").unwrap();
    host.run_internal(r#"
        local r = game:GetService("Replication")
        local defaults = r:GetSimulationSettings()
        assert(defaults.physicsAuthority == "Server" and defaults.playerCollisions)
        assert(defaults.solverIterations == 8 and defaults.maxCcdSubsteps == 4)
        r:SetSimulationSettings({solverIterations = 12, maxCcdSubsteps = 6, interpolationDelayMs = 80})
        r:SetSimulationSettings({physicsAuthority = "Proximity", playerPushes = false})
        r:SetSimulationSettings({motionRate = 24, motionReplication = "Full",
            motionInterpolation = "Linear", maxExtrapolationMs = 0})
        for _, bad in {
            {playerCollisions = false, motionRate = 61}, {motionRate = -1},
            {motionRate = 2.5}, {motionInterpolation = "Curve"}, {maxExtrapolationMs = 251},
            {physicsAuthority = "Client"}, {unknown = true}, {playerPushes = 1},
            {solverIterations = 0}, {solverIterations = 17}, {maxCcdSubsteps = 0},
            {maxCcdSubsteps = 9}, {interpolationDelayMs = 401}
        } do
            assert(not pcall(function() r:SetSimulationSettings(bad) end))
        end
        local s = r:GetSimulationSettings()
        assert(s.physicsAuthority == "Proximity" and s.playerCollisions and not s.playerPushes)
        assert(s.motionRate == 24 and s.motionInterpolation == "Linear")
        assert(s.solverIterations == 12 and s.maxCcdSubsteps == 6 and s.interpolationDelayMs == 80)
        assert(s.maxExtrapolationMs == 0 and s.motionReplication == "Full")
    "#, "settings").unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(world.borrow().simulation_settings().motion_rate, 24);
}

#[test]
fn simulation_settings_reject_client_writes() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world.clone(), "client").unwrap();
    host.run_internal(
        r#"
        local r = game:GetService("Replication")
        assert(r:GetSimulationSettings().playerCollisions)
        local ok, err = pcall(function() r:SetSimulationSettings({playerCollisions = false}) end)
        assert(not ok and string.find(tostring(err), "server%-only"), tostring(err))
    "#,
        "client",
    )
    .unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(world.borrow().simulation_settings().player_collisions);
}

#[test]
fn multiplayer_client_rejects_local_chat_and_server_controls() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().add_player(17, "Alice");
    world.borrow_mut().set_networked(true);
    let client = ScriptHost::new_client(world, "client").unwrap();
    client.set_player_connection(17, 16, Some("192.0.2.1:1234"), std::time::Instant::now());
    run_checked(
        &client,
        r#"
        local players = game:GetService("Players")
        local alice = players:GetPlayerByUserId(17)
        assert(alice ~= nil)
        assert(not pcall(function() players:Chat("local") end))
        assert(not pcall(function() game:GetService("UI"):SendCoreChatMessage("local") end))
        assert(not pcall(function() alice:GetIPAddress() end))
        assert(not pcall(function() alice:GetConnectionInfo() end))
        assert(not pcall(function() alice:SendNotice("hello") end))
        assert(not pcall(function() players:SetAdminCommand("test", nil) end))
        assert(not pcall(function() players:SetJoinFilter(nil) end))
        "#,
        "client-access",
    );
}

#[test]
fn join_filter_reads_transport_and_payload() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local players = game:GetService("Players")
        players:SetJoinFilter(function(attempt)
            assert(attempt.UserId == 17 and attempt.Name == "Alice")
            assert(attempt.JoinPayload == 81)
            assert(attempt.PlayerCount == 0 and attempt.MaxPlayers == 12)
            assert(attempt.IsReconnect == false)
            return false, attempt.IPAddress
        end)
        "#,
        "join-filter",
    );
    let payload = asterune_game_protocol::RemoteValue::Number(81.0);
    for (peer, ip) in [
        ("[::ffff:192.0.2.1]:443", "192.0.2.1"),
        ("[2001:db8::1]:4000", "2001:db8::1"),
        ("192.0.2.1:8090", "192.0.2.1"),
    ] {
        assert_eq!(
            host.filter_join(17, "Alice", Some(peer), &payload, 12),
            Err(ip.into())
        );
    }
    run_checked(&host, "game.Players:SetJoinFilter(nil)", "clear-filter");
    assert_eq!(host.filter_join(17, "Alice", None, &payload, 12), Ok(()));
    world.borrow_mut().add_player(17, "Alice");
    host.set_player_connection(
        17,
        23,
        Some("[2001:db8::1]:4000"),
        std::time::Instant::now(),
    );
    run_checked(
        &host,
        r#"
        local player = game.Players:GetPlayerByUserId(17)
        assert(player:GetIPAddress() == "2001:db8::1")
        local info = player:GetConnectionInfo()
        assert(info.IPAddress == "2001:db8::1" and info.Address == "[2001:db8::1]:4000")
        assert(info.ConnectionId == 23 and info.ConnectedSeconds >= 0)
        assert(not player:SendNotice("   "))
        game.Players.PlayerRemoving:Connect(function(leaving)
            _G.lastIP = leaving:GetIPAddress()
        end)
        "#,
        "read-ip",
    );
    host.fire_player_removing(17);
    run_checked(
        &host,
        r#"
        assert(_G.lastIP == "2001:db8::1")
        local player = game.Players:GetPlayerByUserId(17)
        assert(player:GetIPAddress() == nil and player:GetConnectionInfo() == nil)
        assert(not player:SendNotice("gone"))
        "#,
        "clear-ip",
    );
}
