use crate::WorldRef;
use crate::providers::{Providers, Side, UNAVAILABLE_PREFIX};
use crate::reflection::Variant;
use crate::scripting::tests::{assert_no_script_errors, host, run_checked};
use crate::world::ClientGraphics;

const ASKS: &str = r#"
    local function ask(name, call)
        local ok, err = pcall(call)
        world:SetAttribute(name, if ok then "answered" else tostring(err))
    end
    task.spawn(function()
        ask("store", function()
            game:GetService("Storage"):Open("saves"):Get("k")
        end)
        ask("content", function()
            game:GetService("Assets"):Preload({ "asset://images/logo.png" })
        end)
    end)
"#;

#[track_caller]
fn answer(world: &WorldRef, service: &str) -> String {
    let world = world.borrow();
    let node = world.node(world.world_root_id()).expect("a world");
    match node.attributes.get(service) {
        Some(Variant::String(text)) => text.clone(),
        other => panic!("{service} recorded no answer: {other:?}"),
    }
}

#[test]
fn service_without_provider_fails() {
    let (world, host) = host();
    host.run(ASKS, "ask-everything").unwrap();
    let mut hub = Providers::none();
    for _ in 0..8 {
        host.settle_service_requests(&mut hub, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
    let store = answer(&world, "store");
    assert!(
        store.contains(UNAVAILABLE_PREFIX),
        "storage was answered rather than refused: {store}"
    );
    assert_eq!(
        answer(&world, "content"),
        "answered",
        "a preload always completes"
    );
    run_checked(
        &host,
        r#"
        local status = game:GetService("Assets"):GetStatus("asset://images/logo.png")
        world:SetAttribute("preloadStatus", status.Name)
        "#,
        "preload-status",
    );
    assert_eq!(answer(&world, "preloadStatus"), "Failed");
    assert!(!host.close_pending());
    assert_no_script_errors(&host, "ask-everything");
}

#[test]
fn simulated_hub_serves_storage() {
    let (world, host) = host();
    host.run(ASKS, "ask-everything").unwrap();
    let mut hub = Providers::in_memory();
    for _ in 0..8 {
        host.settle_service_requests(&mut hub, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
    assert_eq!(
        answer(&world, "store"),
        "answered",
        "storage did not complete under a simulation"
    );
    assert_no_script_errors(&host, "ask-everything");
}

#[test]
fn custom_provider_handles_requests() {
    use crate::providers::{ServiceError, StorageProvider};
    use crate::session::{DataStoreRequestMessage, DataStoreResponse};

    struct EverythingIsSeven;
    impl StorageProvider for EverythingIsSeven {
        fn request(
            &mut self,
            _: &DataStoreRequestMessage,
        ) -> Result<DataStoreResponse, ServiceError> {
            Ok(DataStoreResponse::Value {
                value: serde_json::json!(7),
                version: 1,
            })
        }
    }

    let (world, host) = host();
    run_checked(
        &host,
        r#"
        task.spawn(function()
            local value = game:GetService("Storage"):Open("saves"):Get("k")
            world:SetAttribute("store", tostring(value))
        end)
        "#,
        "ask-storage",
    );
    let mut hub = Providers::none().with_storage(EverythingIsSeven);
    for _ in 0..4 {
        host.settle_service_requests(&mut hub, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
    assert_eq!(answer(&world, "store"), "7");
    assert!(hub.storage.is_some());
    assert_no_script_errors(&host, "ask-storage");
}

#[test]
fn provider_doubles_match_across_runtimes() {
    use crate::providers::{FixedClock, ScriptedHttp};
    let clock = FixedClock::at(1_000.0);
    let http = ScriptedHttp::new().answer("https://scores.example/top", 200, "[1,2,3]");
    let mut providers = Providers::doubles()
        .with_clock(clock.clone())
        .with_http(http.clone());
    let world = WorldRef::new(crate::world::World::new());
    providers.attach(&mut world.borrow_mut());
    crate::world_api::WorldEdit::new(&mut world.borrow_mut())
        .http()
        .unwrap()
        .set_http_enabled(true)
        .unwrap();
    let host = crate::scripting::ScriptHost::new(world.clone(), "Doubles").unwrap();
    let call = world.borrow_mut().request_data_store(
        "saves",
        crate::world_api::GLOBAL_SCOPE,
        "best",
        crate::session::DataStoreRequestKind::Set {
            value: serde_json::json!(41),
        },
    );
    assert!(call > 0);
    run_checked(
        &host,
        r#"
        world:SetAttribute("time", os.time())
        world:SetAttribute("now", DateTime.now().UnixTimestamp)
        task.spawn(function()
            world:SetAttribute("best", game:GetService("Storage"):Open("saves"):Increment("best"))
            local reply = game:GetService("Http"):Request({ Url = "https://scores.example/top" })
            world:SetAttribute("body", reply.Body)
        end)
        "#,
        "ask",
    );
    for _ in 0..6 {
        host.settle_service_requests(&mut providers, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "ask");
    let read = |name: &str| {
        world
            .borrow()
            .node(world.borrow().world_root_id())
            .unwrap()
            .attributes
            .get(name)
            .cloned()
    };
    let number = |name: &str| match read(name) {
        Some(Variant::Int(value)) => value as f64,
        Some(Variant::Float(value)) => value,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(number("time"), 1_000.0);
    assert_eq!(number("now"), 1_000.0);
    assert_eq!(number("best"), 42.0, "one store for both languages");
    assert_eq!(read("body"), Some(Variant::String("[1,2,3]".into())));
    assert_eq!(http.requests().len(), 1);
    clock.advance(60.0);
    assert_eq!(
        crate::world_api::WorldRead::new(&world.borrow()).unix_time(),
        1_060.0
    );
    let mut again = crate::world::World::new();
    Providers::doubles().attach(&mut again);
    let mut first = crate::world::World::new();
    Providers::doubles().attach(&mut first);
    assert_eq!(first.next_random(), again.next_random());
}

#[test]
fn graphics_service_reports_settings() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local Graphics = game:GetService("Graphics")
        assert(Graphics.QualityLevel == Enum.GraphicsQuality.Ultra, tostring(Graphics.QualityLevel))
        assert(Graphics.AntiAliasing == Enum.AntiAliasing.Temporal, tostring(Graphics.AntiAliasing))
        _G.qualityChanges = 0
        Graphics:GetPropertyChangedSignal("QualityLevel"):Connect(function()
            _G.qualityChanges += 1
            world:SetAttribute("quality", Graphics.QualityLevel.Name)
        end)
        local ok = pcall(function()
            Graphics.QualityLevel = Enum.GraphicsQuality.Low
        end)
        world:SetAttribute("writable", ok)
        "#,
        "graphics-read",
    );
    let low = ClientGraphics {
        quality: 0,
        anti_aliasing: 1,
    };
    for _ in 0..2 {
        world.borrow_mut().set_client_graphics(low);
        host.step_simulation(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local Graphics = game:GetService("Graphics")
        assert(Graphics.QualityLevel == Enum.GraphicsQuality.Low, tostring(Graphics.QualityLevel))
        assert(Graphics.AntiAliasing == Enum.AntiAliasing.FXAA, tostring(Graphics.AntiAliasing))
        assert(_G.qualityChanges == 1, "heard " .. tostring(_G.qualityChanges) .. " changes")
        "#,
        "graphics-changed",
    );
    assert_eq!(answer(&world, "quality"), "Low");
    let world = world.borrow();
    let world_root = world.node(world.world_root_id()).unwrap();
    assert_eq!(
        world_root.attributes.get("writable"),
        Some(&Variant::Bool(false)),
        "a place cannot pick the player's preset"
    );
}
#[test]
fn json_decode_preserves_array_indices_around_null() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local decoded = json.decode('[null, 42, null, {"values":[null, true, "tail"]}, null, 7]')
        assert(decoded[1] == nil)
        assert(decoded[2] == 42)
        assert(decoded[3] == nil)
        assert(decoded[4].values[1] == nil)
        assert(decoded[4].values[2] == true)
        assert(decoded[4].values[3] == "tail")
        assert(decoded[5] == nil)
        assert(decoded[6] == 7)
        assert(json.decode('null') == nil)
        assert(json.decode('{"active":true,"score":43}').score == 43)
        assert(not pcall(json.decode, '{broken'))
    "#,
        "json-null-indices",
    );
}

#[test]
fn json_round_trips_nulls_empty_containers_and_array_lengths() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local source = '{"a":null,"empty":{},"list":[],"tail":[1,null,null]}'
        local kept = json.decode(source, { keepNull = true })
        assert(json.isNull(kept.a), "keepNull keeps an object's null field")
        assert(kept.a == json.null)
        assert(tostring(json.null) == "json.null")
        -- A decoded document encodes back to itself.
        assert(json.kind(kept.empty) == "object")
        assert(json.kind(kept.list) == "array")
        assert(#kept.tail == 3)
        local again = json.decode(json.encode(kept), { keepNull = true })
        assert(again.a == json.null and json.kind(again.empty) == "object")
        assert(json.kind(again.list) == "array" and #again.tail == 3)
        assert(json.encode(json.decode('{}')) == '{}', "an empty object stays an object")
        assert(json.encode(json.decode('[]')) == '[]')

        local plain = json.decode('[1,null,null]')
        assert(plain[2] == nil and #plain == 3)
        assert(json.encode(plain) == '[1,null,null]')

        assert(json.encode(json.object()) == '{}')
        -- Without keepNull a null reads as nil, but the array keeps its length.
        assert(json.encode(json.array()) == '[]')
        assert(json.encode(json.array({ 1, nil, 3 }, 4)) == '[1,null,3,null]')
        assert(json.encode({ x = json.null }) == '{"x":null}')
        assert(json.encode({}) == '[]', "an unmarked empty table is still an array")
        -- Authored containers.
        local marked = json.object({ [1] = "one" })
        assert(json.encode(marked) == '{"1":"one"}')
        assert(not pcall(json.encode, json.array({ x = 1 })), "an array refuses a named key")
        assert(not pcall(json.decode, '{}', { nope = true }), "an unknown option is refused")
        assert(not pcall(json.array, setmetatable({}, {})), "a foreign metatable is not replaced")
        assert(json.kind({}) == "table" and json.kind(nil) == "nil" and json.kind(json.null) == "null")
    "#,
        "json-round-trip",
    );
}

#[test]
fn script_lighting_edits_persist_and_emit_signals() {
    use crate::datamodel::RuntimeContext;
    use crate::instance::InstanceComponent;
    use crate::serialize;
    use crate::world::World;

    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
            local Lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
            _G.changed = {}
            Lighting.Changed:Connect(function(name) _G.changed[name] = true end)
            Lighting:GetPropertyChangedSignal("ClockTime"):Connect(function() _G.clock = Lighting.ClockTime end)
            Lighting.ClockTime = 6.5
            Lighting.Brightness = 3
            Lighting.Style = Enum.LightingStyle.Realistic
            Lighting.GlobalShadows = true
            Lighting.ShadowColor = Color.new(0.1, 0.2, 0.3)
        "#,
        "set-lighting",
    );
    host.step(1.0 / 60.0);
    crate::scripting::tests::run_checked(
        &host,
        r#"
            assert(_G.clock == 6.5, "GetPropertyChangedSignal fired")
            assert(_G.changed.Brightness and _G.changed.Style and _G.changed.ShadowColor, "Changed fired")
        "#,
        "lighting-signals",
    );
    let bytes = serialize::save_astx(world.borrow().instances()).unwrap();
    let loaded = World::from_instance_arena(
        RuntimeContext::Server,
        serialize::load_astx(&bytes).unwrap(),
    )
    .unwrap();
    assert_eq!(loaded.lighting.clock_time, 6.5);
    assert_eq!(loaded.lighting.brightness, 3.0);
    assert_eq!(
        loaded.lighting.style,
        crate::enums::LIGHTING_STYLE_REALISTIC
    );
    assert!(loaded.lighting.global_shadows);
    assert!((loaded.lighting.shadow_color[2] - 0.3).abs() < 1e-3);

    let mut world = world.borrow_mut();
    let lighting = world.environment_or_new();
    if let Some(InstanceComponent::Environment(service)) =
        world.node_mut(lighting).map(|n| &mut n.component)
    {
        service.record.clock_time = 20.0;
    }
    world.step(1.0 / 60.0);
    assert_eq!(world.lighting.clock_time, 20.0);
    assert_eq!(world.lighting.brightness, 3.0);
}

#[cfg(not(feature = "navigation"))]
#[test]
fn pathfinding_service_requires_navigation() {
    let (world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        "local ok, err = pcall(function() return game:GetService('Navigation') end) \
         assert(not ok and string.find(tostring(err), 'navigation module', 1, true), tostring(err)) \
         assert(game:FindService('Navigation') == nil)",
        "absent",
    );
    assert!(
        world
            .borrow()
            .data_model
            .get_service(crate::instance::ClassId::Navigation)
            .is_none()
    );
}

#[cfg(any(not(feature = "audio"), not(feature = "animation")))]
#[test]
fn disabled_module_hides_service() {
    let mut absent: Vec<(&str, &str)> = Vec::new();
    #[cfg(not(feature = "audio"))]
    absent.push(("Audio", "audio module"));
    #[cfg(not(feature = "animation"))]
    absent.push(("Animations", "animation module"));
    let (world, host) = crate::scripting::tests::host();
    for (service, module) in absent {
        crate::scripting::tests::run_checked(
            &host,
            &format!(
                "local ok, err = pcall(function() return game:GetService('{service}') end) \
                 assert(not ok and string.find(tostring(err), '{module}', 1, true), tostring(err)) \
                 assert(game:FindService('{service}') == nil)"
            ),
            "absent",
        );
        let class = crate::instance::ClassId::from_name(service).unwrap();
        assert!(world.borrow().data_model.get_service(class).is_none());
    }
}

#[test]
fn astra_streams_sockets_and_cancels_http() {
    use crate::providers::ScriptedHttp;
    let http = ScriptedHttp::new()
        .events(
            "https://feed.example/live",
            &[("score", "41"), ("score", "42")],
        )
        .socket("wss://chat.example/room", &["welcome"]);
    let mut providers = Providers::doubles().with_http(http.clone());
    let world = WorldRef::new(crate::world::World::new());
    providers.attach(&mut world.borrow_mut());
    crate::world_api::WorldEdit::new(&mut world.borrow_mut())
        .http()
        .unwrap()
        .set_http_enabled(true)
        .unwrap();
    let host = crate::scripting::ScriptHost::new(world.clone(), "Streams").unwrap();
    run_checked(
        &host,
        r#"
        local Http = game:GetService("Http")
        local log = {}
        local stream = Http:Stream({ Url = "https://feed.example/live", Timeout = 5 })
        assert(stream.Status == "Connecting", stream.Status)
        stream.Opened:Connect(function(head)
            table.insert(log, "opened " .. head.StatusCode .. " " .. tostring(head.Headers["content-type"]))
        end)
        stream.ServerEvent:Connect(function(event)
            table.insert(log, event.Event .. "=" .. event.Data)
        end)
        stream.Finished:Connect(function(ok, err)
            table.insert(log, "finished " .. tostring(ok))
            world:SetAttribute("stream", table.concat(log, "|"))
            world:SetAttribute("streamStatus", stream.Status)
        end)
        local socket = Http:WebSocket({ Url = "wss://chat.example/room", Protocols = { "chat" } })
        local heard = {}
        socket.Opened:Connect(function(protocol)
            table.insert(heard, "open " .. tostring(protocol))
            socket:Send("hello")
        end)
        socket.MessageReceived:Connect(function(text, binary)
            table.insert(heard, text)
            if text == "hello" then
                socket:Close(1000, "done")
            end
        end)
        socket.Closed:Connect(function(code, reason)
            table.insert(heard, "closed " .. code .. " " .. reason)
            world:SetAttribute("socket", table.concat(heard, "|"))
        end)
        local waiting = task.spawn(function()
            Http:Request({ Url = "https://slow.example/", Retries = 2 })
            world:SetAttribute("slow", "answered")
        end)
        task.cancel(waiting)
        local ok, err = pcall(function()
            return Http:WebSocket("https://not-a-socket.example/")
        end)
        world:SetAttribute("badSocket", tostring(err))
        "#,
        "streams",
    );
    for _ in 0..8 {
        host.settle_service_requests(&mut providers, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "streams");
    let read = |name: &str| match world
        .borrow()
        .node(world.borrow().world_root_id())
        .unwrap()
        .attributes
        .get(name)
    {
        Some(Variant::String(text)) => text.clone(),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(
        read("stream"),
        "opened 200 text/event-stream|score=41|score=42|finished true"
    );
    assert_eq!(read("streamStatus"), "Finished");
    assert_eq!(read("socket"), "open chat|welcome|hello|closed 1000 done");
    assert!(
        read("badSocket").contains("ws or wss"),
        "{}",
        read("badSocket")
    );
    let ops = http.ops();
    assert!(
        ops.iter()
            .any(|op| matches!(op, crate::session::HttpOp::Cancel { .. })),
        "the cancelled request was called off: {ops:?}"
    );
    let slow = http
        .requests()
        .into_iter()
        .find(|request| request.url == "https://slow.example/")
        .expect("the slow request was asked");
    assert_eq!(slow.retries, 2);
    assert!(
        !world
            .borrow()
            .node(world.borrow().world_root_id())
            .unwrap()
            .attributes
            .contains_key("slow")
    );
    assert_eq!(
        http.sent(),
        vec![crate::session::SocketMessage::Text("hello".into())]
    );
}

#[test]
fn rust_streams_sockets_and_cancels_http() {
    use crate::providers::{HttpProvider, ScriptedHttp};
    use crate::world_api::{
        HttpRequest, HttpStreamEventKind, WebSocketEventKind, WebSocketRequest, WorldEdit,
        WorldRead,
    };
    let mut http = ScriptedHttp::new()
        .events("https://feed.example/live", &[("tick", "1")])
        .socket("wss://echo.example/", &[]);
    let mut world = crate::world::World::new();
    crate::world_api::WorldEdit::new(&mut world)
        .http()
        .unwrap()
        .set_http_enabled(true)
        .unwrap();
    let (stream, socket, request) = {
        let mut scene = WorldEdit::new(&mut world);
        let mut service = scene.http().unwrap();
        let stream = service
            .stream(HttpRequest::get("https://feed.example/live"))
            .unwrap();
        let socket = service
            .web_socket(WebSocketRequest::new("wss://echo.example/"))
            .unwrap();
        service.send(socket, "ping").unwrap();
        let request = service
            .request(HttpRequest::post("https://api.example/score", "{}").timeout(2.0))
            .unwrap()
            .value;
        assert!(service.cancel(request));
        assert!(!service.cancel(request), "called off once");
        (stream, socket, request)
    };
    for op in world.drain_http_ops() {
        http.submit(op);
    }
    http.submit(crate::session::HttpOp::Request(
        crate::session::HttpRequestMessage {
            call_id: request,
            url: "https://api.example/score".into(),
            ..Default::default()
        },
    ));
    for event in http.poll() {
        world.deliver_http(event);
    }
    let read = WorldRead::new(&world);
    let (results, _) = read.http_results_since(0);
    assert_eq!(results.len(), 1, "the late answer is dropped: {results:?}");
    assert!(
        results[0]
            .result
            .as_ref()
            .unwrap_err()
            .contains("cancelled")
    );
    let (streamed, _) = read.http_stream_events_since(0);
    let kinds: Vec<_> = streamed
        .iter()
        .filter(|event| stream == event.call)
        .map(|event| match &event.kind {
            HttpStreamEventKind::Opened(head) => format!("opened {}", head.status_code),
            HttpStreamEventKind::Received(text) => format!("received {}", text.len()),
            HttpStreamEventKind::ServerEvent(event) => format!("{}={}", event.event, event.data),
            HttpStreamEventKind::Finished(result) => format!("finished {}", result.is_ok()),
        })
        .collect();
    assert_eq!(
        kinds,
        ["opened 200", "received 21", "tick=1", "finished true"]
    );
    let (socketed, _) = read.web_socket_events_since(0);
    assert!(matches!(
        socketed[0].kind,
        WebSocketEventKind::Opened { .. }
    ));
    assert!(socket == socketed[1].call);
    assert!(
        matches!(&socketed[1].kind, WebSocketEventKind::Message(message) if message.text() == "ping")
    );
    assert_eq!(
        read.http().unwrap().call(socket).unwrap().status,
        crate::world_api::HttpCallStatus::Open
    );
}

fn foreign_names(own: &str, services: bool) -> Vec<String> {
    let api: serde_json::Value =
        serde_json::from_str(include_str!("../../../../game-core/astra-api.json")).unwrap();
    let classes = api["classes"].as_array().unwrap();
    let names = |spec: &serde_json::Value| -> Vec<String> {
        spec["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let owned: std::collections::BTreeSet<String> = classes
        .iter()
        .filter(|spec| spec["name"] == own || spec["name"] == "Instance")
        .flat_map(names)
        .collect();
    let foreign: std::collections::BTreeSet<String> = classes
        .iter()
        .filter(|spec| spec["service"] == services)
        .flat_map(names)
        .filter(|name| !owned.contains(name))
        .collect();
    foreign.into_iter().collect()
}

fn assert_children_answer(
    host: &crate::scripting::host::setup::ScriptHost,
    parent: &str,
    names: &[String],
) {
    let list = names
        .iter()
        .map(|name| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    run_checked(
        host,
        &format!(
            r#"
            local parent = {parent}
            local wrong = {{}}
            for _, name in {{ {list} }} do
                local child = Instance.new("Folder")
                child.Name = name
                child.Parent = parent
                local ok, found = pcall(function() return parent[name] end)
                if not ok or found ~= child then
                    table.insert(wrong, name .. " -> " .. string.sub(tostring(found), 1, 60))
                end
                child:Destroy()
            end
            assert(#wrong == 0, #wrong .. " names hide the child:\n" .. table.concat(wrong, "\n"))
            "#
        ),
        "children",
    );
}

#[test]
fn service_child_shadows_foreign_member() {
    let names = foreign_names("Shared", true);
    assert!(names.iter().any(|name| name == "Ping") && names.iter().any(|name| name == "IsServer"));
    let (_world, host) = host();
    assert_children_answer(&host, r#"game:GetService("Shared")"#, &names);
}

#[test]
fn instance_child_shadows_foreign_method() {
    let names = foreign_names("Folder", false);
    assert!(
        names.iter().any(|name| name == "Fire") && names.iter().any(|name| name == "InvokeServer")
    );
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local folder = Instance.new("Folder")
        folder.Name = "Holder"
        folder.Parent = game:GetService("Shared")
        "#,
        "holder",
    );
    assert_children_answer(&host, r#"game:GetService("Shared").Holder"#, &names);
}

#[test]
fn method_errors_name_bad_argument() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local folder = Instance.new("Folder")
        local ok, message = pcall(function() folder:SetAttribute({}, 1) end)
        assert(not ok and string.find(tostring(message), "bad argument #2 to `LuaTreeInstance.SetAttribute`", 1, true), tostring(message))
        "#,
        "bad-argument",
    );
}

#[test]
fn class_methods_resolve_on_declaring_class() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local shared = game:GetService("Shared")
        local event = Instance.new("BindableEvent")
        event.Parent = shared
        local heard
        event.Event:Connect(function(value) heard = value end)
        event:Fire(7)
        assert(heard == 7, tostring(heard))
        assert(event.Fire == event.Fire, "one function per method")
        local ok, message = pcall(function() event.Fire(7) end)
        assert(not ok and string.find(tostring(message), "Expected ':' not '.' calling member function Fire", 1, true), tostring(message))
        local folder = Instance.new("Folder")
        local ok2, message2 = pcall(function() return folder.Fire end)
        assert(not ok2 and string.find(tostring(message2), "Fire is not a valid member of Folder", 1, true), tostring(message2))
        local ok3, message3 = pcall(function() return shared.Ping end)
        assert(not ok3 and string.find(tostring(message3), "Ping is not a valid member of Shared", 1, true), tostring(message3))
        assert(type(game:GetService("Network").Ping) == "number")
        assert(#game:GetService("Players"):GetPlayers() == 0)
        "#,
        "methods",
    );
}
