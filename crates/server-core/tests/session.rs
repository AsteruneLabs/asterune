use std::time::{Duration, Instant};

use asterune_game_core::instance::InstanceArena;
use asterune_game_core::serialize;
use asterune_game_protocol::pieces::Pieces;
use asterune_game_protocol::{ClientMessage, ConnectAccept, ServerMessage, decode, encode};
use asterune_net::{ClientEvent, ClientTransport, Delivery, Lane};
use asterune_net_loopback::LoopbackServer;
use asterune_server_core::{JoinedPlayer, PlaceSource, Server, ServerOptions, profiles};

const GAME: &str = r#"
    local Shared = game:GetService("Shared")

    local ping = Instance.new("RemoteEvent")
    ping.Name = "Ping"
    ping.DeliveryMode = "UnreliableSequenced"
    ping.Channel = 2
    ping.Parent = Shared

    local reliable = Instance.new("RemoteEvent")
    reliable.Name = "Reliable"
    reliable.Parent = Shared

    local floor = Object.block()
    floor.Name = "Floor"
    floor:GetComponent(Geometry).Size = Vector3.new(64, 1, 64)
    floor.Position = Vector3.new(0, -1, 0)
    floor:RemoveComponent(RigidBody)
    floor.Parent = world

    game:GetService("Players").PlayerAdded:Connect(function(player)
        print("joined: " .. player.Name)
    end)
"#;

fn scratch(tag: &str) -> std::path::PathBuf {
    asterune_testkit::scratch(&format!("server-session-{tag}"))
}

pub(crate) fn records_of(message: &ServerMessage) -> Vec<(u64, String)> {
    let ServerMessage::Instances { records, bytes, .. } = message else {
        return Vec::new();
    };
    if records.is_empty() {
        return Vec::new();
    }
    let Ok(tree) = serialize::load_astx_numbered(bytes, records) else {
        return Vec::new();
    };
    records
        .iter()
        .filter_map(|id| tree.get(*id).map(|node| (*id, node.name.clone())))
        .collect()
}

fn whole_message(pieces: &mut Pieces, bytes: &[u8]) -> Option<ServerMessage> {
    match decode(bytes).ok()? {
        ServerMessage::Piece {
            lane,
            index,
            count,
            bytes,
        } => decode(&pieces.accept(lane, index, count, bytes).unwrap()?).ok(),
        message => Some(message),
    }
}

fn pump<T>(
    server: &mut Server,
    mut want: impl FnMut(&mut Server) -> Option<T>,
    patience: Duration,
) -> Option<T> {
    let deadline = Instant::now() + patience;
    while Instant::now() < deadline {
        assert!(server.poll(), "the session ended early");
        if let Some(found) = want(server) {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

#[test]
fn player_joins_without_ticket() {
    let root = scratch("join");
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            game_name: "Test Game".to_owned(),
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .expect("the server starts");

    let player = JoinedPlayer::open("Alice", Default::default());
    assert!(
        player.player_id > 0,
        "an open server still gives a player an id"
    );
    let accept = ConnectAccept {
        player_id: player.player_id,
        tick_rate: asterune_game_protocol::SERVER_TICK_RATE as u16,
        capabilities: asterune_game_protocol::ProtocolCapabilities::CURRENT,
        server_public_key: [0u8; asterune_game_protocol::HANDSHAKE_PUBLIC_KEY_BYTES],
        accept_proof: None,
    };
    let client = listener.connect(encode(&player).unwrap(), encode(&accept).unwrap());

    let Some(ClientEvent::Connected { accept }) = client.poll() else {
        panic!("the first event is the accept");
    };
    assert_eq!(
        decode::<ConnectAccept>(&accept).unwrap().player_id,
        player.player_id
    );

    let joined = pump(
        &mut server,
        |server| (server.player_count() == 1).then_some(()),
        Duration::from_secs(5),
    );
    assert!(joined.is_some(), "the server never took the join");

    let mut received: Vec<ServerMessage> = Vec::new();
    let parts_of = |received: &[ServerMessage]| -> usize {
        received
            .iter()
            .map(|message| records_of(message).len())
            .sum()
    };
    let remotes_of =
        |received: &[ServerMessage]| -> Vec<asterune_game_protocol::RemoteEndpointSnapshot> {
            received
                .iter()
                .flat_map(|message| match message {
                    ServerMessage::JoinData { remotes, .. }
                    | ServerMessage::JoinDataPage { remotes, .. } => remotes.clone(),
                    ServerMessage::NewRemote(remote) => vec![remote.clone()],
                    _ => Vec::new(),
                })
                .filter(|remote| matches!(remote.name.value.as_deref(), Some("Ping" | "Reliable")))
                .collect()
        };
    let got_world = pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(message) = decode::<ServerMessage>(&bytes)
                {
                    received.push(message);
                }
            }
            (parts_of(&received) > 0 && remotes_of(&received).len() >= 2).then_some(())
        },
        Duration::from_secs(20),
    );
    assert!(
        got_world.is_some(),
        "the client never received the world: {received:#?}"
    );

    let remotes = remotes_of(&received);
    assert_eq!(remotes.len(), 2, "both remotes replicated: {remotes:#?}");
    let unreliable = remotes
        .iter()
        .find(|remote| remote.qos.mode == 1)
        .expect("the remote that asked for unreliable-sequenced said so on the wire");
    assert_eq!(unreliable.qos.lane, 2, "and the lane its author chose");
    assert_eq!(
        unreliable.qos.delivery(),
        Delivery::UnreliableSequenced(Lane::STATE),
        "which is what the transport is asked for"
    );
    let plain = remotes
        .iter()
        .find(|remote| remote.id != unreliable.id)
        .unwrap();
    assert_eq!(
        plain.qos.delivery(),
        Delivery::ReliableOrdered(Lane::GAMEPLAY),
        "a remote that said nothing travels the way every remote used to"
    );

    client
        .send(
            &encode(&ClientMessage::Ping(7)).unwrap(),
            Delivery::ReliableOrdered(Lane::CONTROL),
        )
        .unwrap();
    let ponged = pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(ServerMessage::Pong(nonce)) = decode::<ServerMessage>(&bytes)
                {
                    return Some(nonce);
                }
            }
            None
        },
        Duration::from_secs(5),
    );
    assert_eq!(ponged, Some(7), "the server never answered a ping");

    client.close();
    let left = pump(
        &mut server,
        |server| (server.player_count() == 0).then_some(()),
        Duration::from_secs(5),
    );
    assert!(left.is_some(), "the server never noticed the player leave");

    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn full_server_rejects_player() {
    let root = scratch("full");
    let script = root.join("game.astra");
    std::fs::write(&script, "-- nothing at all\n").unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 1,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();

    let join = |name: &str| {
        let player = JoinedPlayer::open(name, Default::default());
        listener.connect(encode(&player).unwrap(), Vec::new())
    };
    let first = join("Alice");
    assert!(
        pump(
            &mut server,
            |server| (server.player_count() == 1).then_some(()),
            Duration::from_secs(5)
        )
        .is_some()
    );

    let second = join("Bob");
    let refused = pump(
        &mut server,
        |_| {
            while let Some(event) = second.poll() {
                if let ClientEvent::Disconnected { reason } = event {
                    return Some(reason);
                }
            }
            None
        },
        Duration::from_secs(5),
    );
    assert_eq!(
        refused.as_deref(),
        Some("server_full"),
        "the second player got in"
    );
    assert_eq!(server.player_count(), 1);

    server.set_joinable(false);
    assert!(!server.is_joinable());
    let third = join("Carol");
    let refused = pump(
        &mut server,
        |_| {
            while let Some(event) = third.poll() {
                if let ClientEvent::Disconnected { .. } = event {
                    return Some(());
                }
            }
            None
        },
        Duration::from_secs(5),
    );
    assert!(refused.is_some(), "a draining server took a player");
    assert_eq!(
        server.player_count(),
        1,
        "the player already in it was not thrown out"
    );
    drop(first);

    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn join_in_progress_toggle() {
    let root = scratch("joinable");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local settings = game:GetService("Settings").Network
        settings.JoinInProgress = false
        local open = Instance.new("RemoteEvent")
        open.Name = "OpenDoors"
        open.Parent = game:GetService("Shared")
        open.OnServerEvent:Connect(function()
            settings.JoinInProgress = true
        end)
        task.delay(0.35, function()
            settings.JoinInProgress = true
        end)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();

    let join = |name: &str| {
        let player = JoinedPlayer::open(name, Default::default());
        listener.connect(encode(&player).unwrap(), Vec::new())
    };

    assert!(
        server.is_joinable(),
        "the operator has not drained anything"
    );
    let early = join("Alice");
    let refused = pump(
        &mut server,
        |_| {
            while let Some(event) = early.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(ServerMessage::Error { code, message }) = decode(&bytes)
                {
                    return Some((code, message));
                }
            }
            None
        },
        Duration::from_secs(5),
    );
    assert_eq!(
        refused,
        Some((
            "not_joinable".to_owned(),
            "This session is not open for joining".to_owned()
        )),
        "the player is told why"
    );
    assert_eq!(server.player_count(), 0);

    let opened = pump(
        &mut server,
        |server| server.is_project_joinable().then_some(()),
        Duration::from_secs(5),
    );
    assert!(opened.is_some(), "the game never opened its doors");
    let later = join("Bob");
    let joined = pump(
        &mut server,
        |server| (server.player_count() == 1).then_some(()),
        Duration::from_secs(5),
    );
    assert!(
        joined.is_some(),
        "a player was refused after the doors opened"
    );
    drop(later);

    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn network_settings_read_at_startup() {
    use asterune_game_core::instance::NetworkSettingsComponent;
    use asterune_game_core::project_settings::{
        NETWORK_JOIN_IN_PROGRESS, NETWORK_REPLICATION_RATE,
    };

    assert!(
        NETWORK_JOIN_IN_PROGRESS.spec().live,
        "the one a script may turn"
    );
    assert!(!NETWORK_REPLICATION_RATE.spec().live);

    let root = scratch("settings");
    let place = root.join("place.astx");
    let mut arena = InstanceArena::new();
    arena.allocate(
        asterune_game_core::instance::ClassId::Network,
        "Network",
        asterune_game_core::instance::InstanceComponent::NetworkSettings(
            NetworkSettingsComponent {
                replication_rate: 60,
                max_players_default: 8,
                connection_timeout: 3.0,
                keepalive_interval: 0.5,
                join_in_progress: false,
                ..NetworkSettingsComponent::default()
            },
        ),
    );
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();

    let read = profiles::network_settings(&PlaceSource {
        place_path: Some(place.display().to_string()),
        ..PlaceSource::default()
    });
    assert_eq!(
        read.replication_rate, 60,
        "the rate did not survive the file"
    );
    assert_eq!(read.max_players_default, 8);
    assert_eq!(read.connection_timeout, 3.0);
    assert_eq!(read.keepalive_interval, 0.5);
    assert!(!read.join_in_progress);

    let bare = root.join("bare.astx");
    std::fs::write(&bare, serialize::save_astx(&InstanceArena::new()).unwrap()).unwrap();
    assert_eq!(
        profiles::network_settings(&PlaceSource {
            place_path: Some(bare.display().to_string()),
            ..PlaceSource::default()
        }),
        NetworkSettingsComponent::default()
    );

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn streaming_sends_nearby_poses() {
    let root = scratch("streaming");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        game:GetService("Settings").Streaming.Enabled = true
        game:GetService("Settings").Streaming.MinRadius = 16
        game:GetService("Settings").Streaming.TargetRadius = 64

        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(256, 1, 256)
        floor.Position = Vector3.new(0, -1, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world

        local away = Object.block()
        away.Name = "FarFloor"
        away:GetComponent(Geometry).Size = Vector3.new(256, 1, 256)
        away.Position = Vector3.new(4000, -1, 0)
        away:RemoveComponent(RigidBody)
        away.Parent = world

        local near = Object.block()
        near.Name = "Near"
        near.Position = Vector3.new(4, 20, 0)
        if not near:HasComponent(RigidBody) then near:AddComponent(RigidBody) end
        near.Parent = world

        local far = Object.block()
        far.Name = "Far"
        far.Position = Vector3.new(4000, 20, 0)
        if not far:HasComponent(RigidBody) then far:AddComponent(RigidBody) end
        far.Parent = world

        local beacon = Object.block()
        beacon.Name = "Beacon"
        beacon.Position = Vector3.new(4000, 40, 0)
        if not beacon:HasComponent(RigidBody) then beacon:AddComponent(RigidBody) end
        beacon.Parent = world
        local replication = game:GetService("Replication")
        assert(replication:SetAlwaysRelevant(beacon))
        assert(replication:IsAlwaysRelevant(beacon))
        assert(not replication:IsAlwaysRelevant(far))

        _G.ids = { near = near, far = far, beacon = beacon }
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();

    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());
    assert!(
        pump(
            &mut server,
            |server| (server.player_count() == 1).then_some(()),
            Duration::from_secs(5)
        )
        .is_some(),
        "the player never joined"
    );

    let mut names: std::collections::HashMap<u64, String> = std::collections::HashMap::new();
    let mut posed: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            let Ok(message) = decode::<ServerMessage>(&bytes) else {
                continue;
            };
            names.extend(records_of(&message));
            if let ServerMessage::Physics { bodies, .. } = message {
                posed.extend(bodies.iter().map(|body| body.body));
            }
        }
        let named: std::collections::HashSet<&str> = posed
            .iter()
            .filter_map(|id| names.get(id))
            .map(String::as_str)
            .collect();
        if named.contains("Near") && named.contains("Beacon") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let named: std::collections::HashSet<&str> = posed
        .iter()
        .filter_map(|id| names.get(id))
        .map(String::as_str)
        .collect();
    assert!(
        named.contains("Near"),
        "a part the player is standing next to was not sent: {named:?}"
    );
    assert!(
        named.contains("Beacon"),
        "SetAlwaysRelevant did not override the distance: {named:?}"
    );
    assert!(
        !named.contains("Far"),
        "a part four thousand metres away was sent anyway: {named:?}"
    );

    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn post_simulation_same_tick_physics() {
    let root = scratch("frame-order");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local Time = game:GetService("Time")

        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(64, 1, 64)
        floor.Position = Vector3.new(0, -1, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world

        local ball = Object.block()
        ball.Name = "Ball"
        ball.Position = Vector3.new(4000, 400, 0)
        if not ball:HasComponent(RigidBody) then ball:AddComponent(RigidBody) end
        ball.Parent = world

        local phases = {}
        local function note(name)
            return function()
                if #phases < 3 then
                    table.insert(phases, name)
                end
            end
        end
        Time.BeforeAnimation:Connect(note("BeforeAnimation"))
        Time.BeforeSimulation:Connect(note("BeforeSimulation"))
        Time.Update:Connect(note("Update"))

        local frames = {}
        local current
        Time.BeforeSimulation:Connect(function()
            current = { pre = ball.Position.Y }
        end)
        Time.Update:Connect(function()
            if not current or #frames >= 30 then
                return
            end
            current.post = ball.Position.Y
            table.insert(frames, current)
            current = nil
            if #frames < 30 then
                return
            end
            local verdict = "ok"
            if table.concat(phases, ",") ~= "BeforeAnimation,BeforeSimulation,Update" then
                verdict = "phases " .. table.concat(phases, ",")
            end
            for index = 3, #frames do
                if not (frames[index].post < frames[index].pre) then
                    verdict = "no physics inside tick " .. index
                    break
                end
                if frames[index].pre ~= frames[index - 1].post then
                    verdict = "moved between ticks " .. index
                    break
                end
            end
            local report = Object.block()
            report.Name = "Verdict: " .. verdict
            report:RemoveComponent(RigidBody)
            report.Position = Vector3.new(0, 4, 0)
            report.Parent = world
        end)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(800));

    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());
    let verdict = pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                let ClientEvent::Payload(bytes) = event else {
                    continue;
                };
                let Ok(message) = decode::<ServerMessage>(&bytes) else {
                    continue;
                };
                if let Some((_, name)) = records_of(&message)
                    .into_iter()
                    .find(|(_, name)| name.starts_with("Verdict: "))
                {
                    return Some(name);
                }
            }
            None
        },
        Duration::from_secs(20),
    );
    assert_eq!(verdict.as_deref(), Some("Verdict: ok"));

    client.close();
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn join_page_follows_complete_place_transfer() {
    use asterune_game_core::instance::{ClassId, InstanceComponent, ScriptComponent};

    use asterune_server_core::{PlayerEntry, PluginContext, ServerPlugin};

    struct JoinNotice;
    impl ServerPlugin for JoinNotice {
        fn joined(&mut self, player: &PlayerEntry, server: &mut PluginContext<'_>) {
            server.message(Some(player.player_id), "Hello");
        }
    }

    let root = scratch("join-after-place");
    let place = root.join("place.astx");
    let world = asterune_game_core::World::new();
    let mut arena = world.data_model.instances;
    let shared = arena
        .iter()
        .find(|node| node.class == ClassId::Shared)
        .unwrap()
        .id;
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let numbers: Vec<String> = (0..40_000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 1_000_000).to_string()
        })
        .collect();
    let filler = arena.allocate(
        ClassId::ModuleScript,
        "Filler",
        InstanceComponent::Script(ScriptComponent {
            source: format!("return {{ {} }}", numbers.join(", ")),
            ..Default::default()
        }),
    );
    arena.set_parent(filler, Some(shared)).unwrap();
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            plugins: vec![Box::new(JoinNotice)],
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let mut heard: Vec<Option<(u16, u16)>> = Vec::new();
    let mut greeted = false;
    let (mut place_delivery, mut scene_delivery) = (None, None);
    pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                let ClientEvent::Payload(bytes) = event else {
                    continue;
                };
                match decode::<ServerMessage>(&bytes) {
                    Ok(ServerMessage::PlaceContent {
                        chunk_index,
                        chunk_count,
                        delivery,
                        ..
                    }) => {
                        heard.push(Some((chunk_index, chunk_count)));
                        place_delivery = Some(delivery);
                    }
                    Ok(ServerMessage::JoinDataPage { .. } | ServerMessage::JoinData { .. }) => {
                        heard.push(None)
                    }
                    Ok(ServerMessage::Notice { message, .. }) if message == "Hello" => {
                        assert_eq!(heard.last(), Some(&None), "welcome preceded place entry");
                        greeted = true;
                    }
                    Ok(ServerMessage::SceneChanged { delivery, .. }) => {
                        scene_delivery = Some(delivery)
                    }
                    _ => {}
                }
            }
            (greeted && heard.contains(&None) && scene_delivery.is_some()).then_some(())
        },
        Duration::from_secs(5),
    )
    .expect("the join page and the scene came");
    assert!(place_delivery.is_some_and(|delivery| delivery != 0));
    assert_eq!(
        scene_delivery, place_delivery,
        "the scene belongs to the place it came with"
    );
    let chunks = heard.iter().flatten().count();
    assert!(chunks > 1, "the place went in chunks: {heard:?}");
    assert_eq!(
        heard.last(),
        Some(&None),
        "every chunk of the place came before the join page: {heard:?}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn server_component_write_reaches_client() {
    use asterune_game_core::instance::{ClassId, InstanceComponent, ScriptComponent};
    use asterune_game_protocol::{ComponentValue, ReplicaTarget};

    let root = scratch("components");
    let place = root.join("place.astx");
    let world = asterune_game_core::World::new();
    let mut arena = world.data_model.instances;
    let storage = arena
        .iter()
        .find(|node| node.class == ClassId::Shared)
        .unwrap()
        .id;
    let definition = arena.allocate(
        ClassId::ComponentDefinition,
        "Vitality",
        InstanceComponent::Script(ScriptComponent {
            source: "return Component.define({ Current = Component.number(100, { min = 0 }), \
                     Max = Component.number(100) })"
                .into(),
            disabled: false,
            ..Default::default()
        }),
    );
    arena.set_parent(definition, Some(storage)).unwrap();
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local zombie = Object.block()
        zombie.Name = "Zombie"
        zombie:RemoveComponent(RigidBody)
        zombie.Parent = world
        zombie:AddComponent(Vitality, { Current = 80 })
        zombie:AddTag("Enemy")
        local frames = 0
        game:GetService("Time").Update:Connect(function()
            frames += 1
            if frames == 30 then
                zombie:GetComponent(Vitality).Current = 12
            end
        end)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let mut content_ids: Vec<u64> = Vec::new();
    let mut zombie: Option<u64> = None;
    let mut rows: Vec<(ReplicaTarget, f64)> = Vec::new();
    let values_of = |rows: &[(ReplicaTarget, f64)], zombie: Option<u64>| -> Vec<f64> {
        rows.iter()
            .filter(|(target, _)| Some(*target) == zombie.map(ReplicaTarget::Instance))
            .map(|(_, value)| *value)
            .collect()
    };
    let mut tagged = false;
    let mut declared = false;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && !values_of(&rows, zombie).contains(&12.0) {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            let Ok(message) = decode::<ServerMessage>(&bytes) else {
                continue;
            };
            match message {
                ServerMessage::PlaceContent {
                    chunk_index: 0,
                    content_ids: ids,
                    ..
                } => content_ids = ids,
                message @ ServerMessage::Instances { .. } => {
                    if let Some((id, _)) = records_of(&message)
                        .into_iter()
                        .find(|(_, name)| name == "Zombie")
                    {
                        zombie = Some(id);
                    }
                }
                ServerMessage::Components { update, .. } => {
                    declared |= update.declared.iter().any(|entry| {
                        entry.name == "Vitality" && entry.fields == ["Current", "Max"]
                    });
                    for change in &update.changed {
                        if let Some(ComponentValue::Number(current)) = change.values.first() {
                            rows.push((change.target, *current));
                        }
                    }
                    tagged |= update.tags.iter().any(|tags| tags.tags == ["Enemy"]);
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        content_ids.contains(&definition),
        "the definition went with the place, under the server's id"
    );
    assert!(declared, "the client was told what component index 0 is");
    assert!(tagged, "the tag went with the part");
    let values = values_of(&rows, zombie);
    assert_eq!(
        values.first(),
        Some(&80.0),
        "the join carried the row as it was: {values:?}"
    );
    assert_eq!(
        values.last(),
        Some(&12.0),
        "the script's write followed: {values:?}"
    );

    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn world_model_replicates_as_tree() {
    use asterune_game_protocol::{ComponentValue, ReplicaTarget};

    let root = scratch("tree");
    let place = root.join("place.astx");
    let world = asterune_game_core::World::new();
    let mut arena = world.data_model.instances;
    let storage = arena
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Shared)
        .unwrap()
        .id;
    let definition = arena.allocate(
        asterune_game_core::instance::ClassId::ComponentDefinition,
        "Vitality",
        asterune_game_core::instance::InstanceComponent::Script(
            asterune_game_core::instance::ScriptComponent {
                source: "return Component.define({ Current = Component.number(100) })".into(),
                disabled: false,
                ..Default::default()
            },
        ),
    );
    arena.set_parent(definition, Some(storage)).unwrap();
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local horde = Instance.new("Folder")
        horde.Name = "Horde"
        horde.Parent = world
        local zombie = Instance.new("Object")
        zombie.Name = "Zombie"
        zombie.Parent = horde
        local body = Object.block()
        body.Name = "Body"
        body:RemoveComponent(RigidBody)
        body.Parent = zombie
        zombie:AddComponent(Vitality, { Current = 33 })
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let mut shapes: std::collections::HashMap<u64, (String, String, u64)> = Default::default();
    let mut parents: std::collections::HashMap<u64, u64> = Default::default();
    let mut parts: std::collections::HashMap<String, u64> = Default::default();
    let mut health: Option<(ReplicaTarget, f64)> = None;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline
        && (health.is_none() || !parts.contains_key("Zombie") || !parts.contains_key("Body"))
    {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match decode::<ServerMessage>(&bytes) {
                Ok(message @ ServerMessage::Instances { .. }) => {
                    if let ServerMessage::Instances { updates, .. } = &message {
                        for update in updates {
                            if let asterune_game_protocol::InstanceUpdate::Create {
                                id,
                                parent: Some(parent),
                            } = update
                            {
                                parents.insert(*id, *parent);
                            }
                        }
                    }
                    parts.extend(
                        records_of(&message)
                            .into_iter()
                            .map(|(id, name)| (name, id)),
                    );
                }
                Ok(ServerMessage::Components { update, .. }) => {
                    for shape in &update.instances {
                        shapes.insert(
                            shape.id,
                            (shape.class.clone(), shape.name.clone(), shape.parent),
                        );
                    }
                    parents.extend(update.parents.iter().copied());
                    for change in &update.changed {
                        if let Some(ComponentValue::Number(value)) = change.values.first() {
                            health = Some((change.target, *value));
                        }
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let (horde, _) = shapes
        .iter()
        .find(|(_, (class, name, _))| class == "Folder" && name == "Horde")
        .expect("the Folder was sent");
    let zombie = parts.get("Zombie").expect("the Object was sent");
    assert_eq!(parents.get(zombie), Some(horde), "inside the Folder");
    let body = parts.get("Body").expect("the body came with the join");
    assert_eq!(parents.get(body), Some(zombie), "the body is the Object's");
    assert_eq!(
        health,
        Some((ReplicaTarget::Instance(*zombie), 33.0)),
        "and the Object's component came with it"
    );

    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn audience_and_view_origin_filter_replication() {
    let root = scratch("audiences");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        game:GetService("Settings").Streaming.Enabled = true
        game:GetService("Settings").Streaming.MinRadius = 16
        game:GetService("Settings").Streaming.TargetRadius = 64
        local floor = Object.block()
        floor:GetComponent(Geometry).Size = Vector3.new(256, 1, 256)
        floor.Position = Vector3.new(0, -1, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world
        local farFloor = floor:Clone()
        farFloor.Position = Vector3.new(4000, -1, 0)
        farFloor.Parent = world
        local replication = game:GetService("Replication")
        local function part(name, position, anchored)
            local p = Object.block()
            p.Name = name
            p.Position = position
            if anchored then p:RemoveComponent(RigidBody) elseif not p:HasComponent(RigidBody) then p:AddComponent(RigidBody) end
            p.Parent = world
            return p
        end
        game:GetService("Players").PlayerAdded:Connect(function(player)
            if player.Name == "Alice" then
                local loot = part("AlicesLoot", Vector3.new(2, 1, 2), true)
                local face = Instance.new("Decal", loot)
                face.Name = "AlicesLootFace"
                replication:SetAudience(loot, { player })
                assert(#replication:GetAudience(loot) == 1)
                task.delay(1, function()
                    local later = part("AlicesLater", Vector3.new(3, 1, 3), true)
                    local face = Instance.new("Decal", later)
                    face.Name = "AlicesLaterFace"
                    replication:SetAudience(later, { player })
                    part("Everyones", Vector3.new(4, 1, 4), true)
                end)
            else
                part("Distant", Vector3.new(4000, 20, 0), false)
                -- Their interest centres on an Object far away.
                local far = Instance.new("Object")
                far.Position = Vector3.new(4000, 0, 0)
                far.Parent = world
                player.Focus = far
            end
        end)
        "#,
    )
    .unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let alice = listener.connect(
        encode(&JoinedPlayer::open("Alice", Default::default())).unwrap(),
        Vec::new(),
    );
    assert!(
        pump(
            &mut server,
            |server| (server.player_count() == 1).then_some(()),
            Duration::from_secs(5)
        )
        .is_some()
    );
    let bob = listener.connect(
        encode(&JoinedPlayer::open("Bob", Default::default())).unwrap(),
        Vec::new(),
    );
    #[derive(Default)]
    struct Seen {
        names: std::collections::HashMap<u64, String>,
        posed: std::collections::HashSet<u64>,
        pieces: Pieces,
    }
    impl Seen {
        fn has(&self, name: &str) -> bool {
            self.names.values().any(|known| known == name)
        }
        fn posed(&self, name: &str) -> bool {
            self.posed
                .iter()
                .any(|id| self.names.get(id).is_some_and(|known| known == name))
        }
    }
    let read = |client: &asterune_net_loopback::LoopbackClient, seen: &mut Seen| {
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match whole_message(&mut seen.pieces, &bytes) {
                Some(message @ ServerMessage::Instances { .. }) => {
                    seen.names.extend(records_of(&message));
                }
                Some(ServerMessage::Physics { bodies, .. }) => {
                    seen.posed.extend(bodies.iter().map(|body| body.body));
                }
                _ => {}
            }
        }
    };
    let (mut a, mut b) = (Seen::default(), Seen::default());
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        assert!(server.poll());
        read(&alice, &mut a);
        read(&bob, &mut b);
        if a.has("AlicesLater")
            && a.has("AlicesLaterFace")
            && b.has("Everyones")
            && b.posed("Distant")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.has("AlicesLoot") && a.has("AlicesLater") && a.has("Everyones"));
    assert!(b.has("Everyones"), "Bob is sent what has no audience");
    assert!(
        !b.has("AlicesLoot"),
        "Bob joined after the loot, and was not sent it"
    );
    assert!(!b.has("AlicesLater"), "nor what was made for Alice later");
    assert!(a.has("AlicesLootFace") && a.has("AlicesLaterFace"));
    assert!(
        !b.has("AlicesLootFace") && !b.has("AlicesLaterFace"),
        "faces inherit their parts' audiences"
    );
    assert!(
        b.posed("Distant"),
        "Bob sees from his viewing origin, 4000 m off"
    );
    assert!(!a.posed("Distant"), "Alice does not");
    drop((alice, bob));
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scripted_collision_groups_reach_joined_and_joining_clients() {
    let root = scratch("collision-groups");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local Physics = game:GetService("Physics")
        Physics:RegisterCollisionGroup("Ghosts")
        Physics:RegisterCollisionGroup("Walls")
        game:GetService("Players").PlayerAdded:Connect(function()
            Physics:CollisionGroupSetCollidable("Ghosts", "Walls", false)
        end)
        "#,
    )
    .unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    for name in ["Alice", "Bob"] {
        let player = JoinedPlayer::open(name, Default::default());
        let client = listener.connect(encode(&player).unwrap(), Vec::new());
        let mut pieces = Pieces::default();
        let mut world = asterune_game_core::World::new_with_context(
            asterune_game_core::datamodel::RuntimeContext::Client,
        );
        world.instances_mut().use_client_ids();
        world.set_networked(true);
        let apart = pump(
            &mut server,
            |_| {
                while let Some(event) = client.poll() {
                    let ClientEvent::Payload(bytes) = event else {
                        continue;
                    };
                    if let Some(ServerMessage::Instances {
                        updates,
                        records,
                        bytes,
                        ..
                    }) = whole_message(&mut pieces, &bytes)
                    {
                        let problems = world.apply_instance_updates(updates, &records, &bytes);
                        assert!(problems.is_empty(), "{problems:?}");
                    }
                }
                let groups = world.collision_groups();
                (groups.has_group("Ghosts") && !groups.are_collidable("Ghosts", "Walls"))
                    .then_some(())
            },
            Duration::from_secs(5),
        );
        assert!(apart.is_some(), "{name} never had the server's groups");
    }
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn instance_properties_replicate_individually() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    use asterune_game_protocol::InstanceUpdate;

    let root = scratch("instances");
    let place = root.join("place.astx");
    let world = asterune_game_core::World::new();
    let mut arena = world.data_model.instances;
    let world_root = arena
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let label = arena.allocate(ClassId::BindableEvent, "hello", InstanceComponent::None);
    arena.set_parent(label, Some(world_root)).unwrap();
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local frames = 0
        game:GetService("Time").Update:Connect(function()
            frames += 1
            if frames == 30 then
                world.hello.Name = "lit"
            end
        end)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let mut created = None;
    let mut changed = None;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && changed.is_none() {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            let Ok(ServerMessage::Instances {
                updates,
                records,
                bytes,
                ..
            }) = decode::<ServerMessage>(&bytes)
            else {
                continue;
            };
            let tree = serialize::load_astx_numbered(&bytes, &records).unwrap();
            let value = || match tree.get(label) {
                Some(node) => node.name.clone(),
                None => panic!("the label's record is missing"),
            };
            for update in updates {
                match update {
                    InstanceUpdate::Create { id, parent } if id == label => {
                        assert_eq!(parent, Some(world_root));
                        created = Some(value());
                    }
                    InstanceUpdate::Change { id, properties } if id == label => {
                        assert_eq!(properties, ["Name"], "only what changed travels");
                        changed = Some(value());
                    }
                    _ => {}
                }
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        created.as_deref(),
        Some("hello"),
        "World's value is not in the client half of the place: the join made it"
    );
    assert_eq!(
        changed.as_deref(),
        Some("lit"),
        "the script's write followed"
    );

    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn nearby_clients_receive_server_entities() {
    use asterune_game_core::datamodel::RuntimeContext;

    let root = scratch("entities");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local volley = Instance.new("Folder")
        volley.Name = "Volley"
        volley.Parent = world
        local ball = Entities.mesh(Enum.Shape.Ball, Vector3.new(0.5, 0.5, 0.5))
        Entities.spawn(40, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i % 8, 3, i // 8) } end,
            [Entity.Mesh] = { Asset = ball },
        }, { owner = volley, mode = "Server" })
        local frames = 0
        game:GetService("Time").Update:Connect(function()
            frames += 1
            if frames <= 60 then
                Entities.spawn(1, {
        -- And one each frame for a second, which arrive as they're made.
                    [Entity.Transform] = { Position = Vector3.new(-4, 3, frames * 0.1) },
                    [Entity.Mesh] = { Asset = ball },
                }, { owner = volley, mode = "Server" })
            end
        end)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let mut mirror = asterune_game_core::World::new_with_context(RuntimeContext::Client);
    let owner = {
        let root = mirror.world_root_id();
        mirror.entities_mut().owner_for(root)
    };
    let mut payloads = 0;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && mirror.entities().mirror().len() < 100 {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            if let Ok(ServerMessage::Entities { bytes, .. }) = decode::<ServerMessage>(&bytes) {
                payloads += 1;
                mirror
                    .entities_mut()
                    .apply_payload(&bytes, owner)
                    .expect("a payload the client can read");
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let held = mirror.entities().mirror().len();
    assert_eq!(
        held, 100,
        "the client holds every Server entity near it ({payloads} payloads)"
    );
    assert_eq!(
        mirror.entities().meshes().len(),
        1,
        "the mesh came once, as what it is"
    );
    assert_eq!(mirror.entities().world().len(), 100);

    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cached_client_fetches_meshes_by_hash() {
    use asterune_game_core::blobs::{BlobHash, BlobKind};
    use asterune_game_core::instance::GeometryComponent;

    let root = scratch("blob-cache");
    let place = root.join("place.astx");
    let mut world = asterune_game_core::World::new();
    let world_root = world.world_root_id();
    let id = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(id, Some(world_root));
    let mesh = asterune_geometry::part_mesh(asterune_geometry::Shape::Ball, glam::Vec3::splat(3.0));
    let encoded = asterune_geometry::encode_mesh(&mesh);
    if let Some(object) = world.object_mut(id) {
        object.body = None;
        object.geometry.as_mut().unwrap().source =
            asterune_game_core::instance::object::GeometrySource::Mesh(Box::new(
                GeometryComponent::from_mesh(mesh),
            ));
    }
    std::fs::write(&place, serialize::save_astx(world.instances()).unwrap()).unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let mut player = JoinedPlayer::open("Alice", Default::default());
    player.blob_cache = true;
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let expected = (BlobKind::Mesh as u8, BlobHash::of(&encoded).0);
    let mut requested = false;
    let mut joined = Pieces::default();
    let mut pieces: Vec<Vec<u8>> = Vec::new();
    let mut whole = None;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && whole.is_none() {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match whole_message(&mut joined, &bytes) {
                Some(ServerMessage::Instances { bytes, blobs, .. })
                    if !requested && blobs.contains(&expected) =>
                {
                    assert!(
                        serialize::is_local_astx(&bytes),
                        "the batch names its meshes by hash"
                    );
                    let probe = &encoded[..encoded.len().min(64)];
                    assert!(
                        !bytes.windows(probe.len()).any(|window| window == probe),
                        "and carries no mesh"
                    );
                    requested = true;
                    client
                        .send(
                            &encode(&ClientMessage::BlobRequest {
                                blobs: vec![expected],
                            })
                            .unwrap(),
                            Delivery::ReliableOrdered(Lane::CONTROL),
                        )
                        .unwrap();
                }
                Some(ServerMessage::Blob {
                    blob,
                    chunk_index,
                    chunk_count,
                    bytes,
                }) => {
                    assert!(requested, "unsolicited blob");
                    assert_eq!(blob, expected, "only what was asked for");
                    assert!(chunk_count > 0, "the server has it");
                    if pieces.is_empty() {
                        pieces = vec![Vec::new(); chunk_count as usize];
                    }
                    pieces[chunk_index as usize] = bytes;
                    if chunk_index + 1 == chunk_count {
                        let bytes: Vec<u8> = pieces.concat();
                        assert_eq!(BlobHash::of(&bytes).0, blob.1, "what its name says");
                        whole = Some(bytes);
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let whole = whole.expect("the mesh was fetched");
    assert_eq!(whole, encoded, "the mesh's bytes");
    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn server_simulates_and_acknowledges_player_input() {
    use asterune_game_protocol::{TickInput, prediction::quantize_direction};
    const GAME: &str = r#"
        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(128, 1, 128)
        floor.Position = Vector3.new(0, -0.5, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world
        game:GetService("Players").PlayerAdded:Connect(function(player)
            local pawn = Object.block({ Parent = world })
            pawn.Name = "Pawn"
            pawn.Position = Vector3.new(0, 2, 0)
            pawn:AddComponent(Movement)
            player:Control(pawn)
        end)
    "#;
    let root = scratch("predicted");
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());
    pump(
        &mut server,
        |server| (server.player_count() == 1).then_some(()),
        Duration::from_secs(5),
    )
    .expect("joined");
    let mut controlled = None;
    let mut states = Vec::new();
    let hear = |controlled: &mut Option<u64>,
                states: &mut Vec<asterune_game_protocol::ObjectState>| {
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match decode::<ServerMessage>(&bytes) {
                Ok(
                    ServerMessage::PlayerJoined(snapshot)
                    | ServerMessage::PlayerStateChanged(snapshot),
                ) => {
                    if snapshot.controlled.is_some() {
                        *controlled = snapshot.controlled;
                    }
                }
                Ok(
                    ServerMessage::JoinData { players, .. }
                    | ServerMessage::JoinDataPage { players, .. },
                ) => {
                    if let Some(found) = players.iter().find_map(|snapshot| snapshot.controlled) {
                        *controlled = Some(found);
                    }
                }
                Ok(ServerMessage::Predicted { state, .. }) => states.push(state),
                _ => {}
            }
        }
    };
    let object = pump(
        &mut server,
        |_| {
            hear(&mut controlled, &mut states);
            controlled
        },
        Duration::from_secs(3),
    )
    .expect("the player controls the pawn");
    let mut sent: Vec<TickInput> = Vec::new();
    let tick_time = Duration::from_secs_f64(1.0 / 60.0);
    let mut next = Instant::now();
    for tick in 1..=90u32 {
        sent.push(TickInput {
            tick,
            direction: quantize_direction([1.0, 0.0, 0.0]),
            flags: 0,
            camera_yaw: 0,
            room_step: [0; 2],
            custom: Vec::new(),
        });
        if tick % 2 == 0 && tick % 10 != 4 {
            let inputs = sent[sent.len().saturating_sub(6)..].to_vec();
            client
                .send(
                    &encode(&ClientMessage::Inputs {
                        delivery: 0,
                        object,
                        inputs,
                    })
                    .unwrap(),
                    Delivery::Unreliable(Lane::GAMEPLAY),
                )
                .unwrap();
        }
        next += tick_time;
        while Instant::now() < next {
            assert!(server.poll());
            hear(&mut controlled, &mut states);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    for tick in 91..=150u32 {
        sent.push(TickInput {
            tick,
            direction: [0; 3],
            flags: 0,
            camera_yaw: 0,
            room_step: [0; 2],
            custom: Vec::new(),
        });
        let inputs = sent[sent.len().saturating_sub(6)..].to_vec();
        client
            .send(
                &encode(&ClientMessage::Inputs {
                    delivery: 0,
                    object,
                    inputs,
                })
                .unwrap(),
                Delivery::Unreliable(Lane::GAMEPLAY),
            )
            .unwrap();
        next += tick_time;
        while Instant::now() < next {
            assert!(server.poll());
            hear(&mut controlled, &mut states);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(
        states.len() > 30,
        "the server answers as it steps: {} states",
        states.len()
    );
    assert!(
        states.windows(2).all(|pair| pair[1].tick > pair[0].tick),
        "for later and later ticks"
    );
    let last = states.last().unwrap();
    assert!(
        last.tick >= 140,
        "it stepped the ticks it was sent: {}",
        last.tick
    );
    let x = last.position.0[0];
    assert!(
        x > 5.5 && x < 7.0,
        "walked as its inputs said, none lost: x = {x}"
    );
    assert!(
        last.grounded() && last.velocity.iter().all(|axis| axis.abs() < 5),
        "and stopped: {last:?}"
    );
}

#[test]
fn joining_player_controls_spawned_character() {
    use asterune_game_protocol::{TickInput, prediction::quantize_direction};
    const GAME: &str = r#"
        game:GetService("Settings"):SetAttribute("Packages", "@asterune/character")
        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(128, 1, 128)
        floor.Position = Vector3.new(0, -0.5, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world
    "#;
    let root = scratch("package-body");
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());
    pump(
        &mut server,
        |server| (server.player_count() == 1).then_some(()),
        Duration::from_secs(5),
    )
    .expect("joined");
    let mut controlled = None;
    let mut states = Vec::new();
    let hear = |controlled: &mut Option<u64>,
                states: &mut Vec<asterune_game_protocol::ObjectState>| {
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match decode::<ServerMessage>(&bytes) {
                Ok(
                    ServerMessage::PlayerJoined(snapshot)
                    | ServerMessage::PlayerStateChanged(snapshot),
                ) => {
                    if snapshot.controlled.is_some() {
                        *controlled = snapshot.controlled;
                    }
                }
                Ok(
                    ServerMessage::JoinData { players, .. }
                    | ServerMessage::JoinDataPage { players, .. },
                ) => {
                    if let Some(found) = players.iter().find_map(|snapshot| snapshot.controlled) {
                        *controlled = Some(found);
                    }
                }
                Ok(ServerMessage::Predicted { state, .. }) => states.push(state),
                _ => {}
            }
        }
    };
    let object = pump(
        &mut server,
        |_| {
            hear(&mut controlled, &mut states);
            controlled
        },
        Duration::from_secs(3),
    )
    .expect("the package gave them a body they control");
    let mut sent: Vec<TickInput> = Vec::new();
    let tick_time = Duration::from_secs_f64(1.0 / 60.0);
    let mut next = Instant::now();
    for tick in 1..=120u32 {
        let direction = if tick <= 60 {
            quantize_direction([1.0, 0.0, 0.0])
        } else {
            [0; 3]
        };
        sent.push(TickInput {
            tick,
            direction,
            flags: 0,
            camera_yaw: 0,
            room_step: [0; 2],
            custom: Vec::new(),
        });
        if tick % 2 == 0 {
            let inputs = sent[sent.len().saturating_sub(6)..].to_vec();
            client
                .send(
                    &encode(&ClientMessage::Inputs {
                        delivery: 0,
                        object,
                        inputs,
                    })
                    .unwrap(),
                    Delivery::Unreliable(Lane::GAMEPLAY),
                )
                .unwrap();
        }
        next += tick_time;
        while Instant::now() < next {
            assert!(server.poll());
            hear(&mut controlled, &mut states);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let first = states
        .first()
        .expect("the server answers the body's inputs");
    let last = states.last().unwrap();
    assert!(
        last.position.0[0] - first.position.0[0] > 2.0,
        "the body walked +X: {:?} -> {:?}",
        first.position,
        last.position
    );
    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn graph_state_replicates_to_nonanimating_players() {
    use asterune_game_protocol::{GraphSource, GraphUpdate};
    const KEY: &str = "@asterune/character:Animations";
    const GAME: &str = r#"
        game:GetService("Settings"):SetAttribute("Packages", "@asterune/character")
        local Scenes = game:GetService("Scenes")
        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(128, 1, 128)
        floor.Position = Vector3.new(0, -0.5, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world
        local npc = Scenes:Instantiate("@asterune/character:Body")
        npc.Name = "Npc"
        npc.Parent = world
        local graph = npc:GetComponent(Animator):LoadGraph(Scenes:Instantiate("@asterune/character:Animations"))
        graph:Set("Speed", 3)
        local take = Instance.new("RemoteEvent", game:GetService("Shared"))
        take.Name = "TakeNpc"
        take.OnServerEvent:Connect(function(player) player:Control(npc) end)
    "#;
    let root = scratch("animation");
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let alice = listener.connect(
        encode(&JoinedPlayer::open("Alice", Default::default())).unwrap(),
        Vec::new(),
    );
    let bob = listener.connect(
        encode(&JoinedPlayer::open("Bob", Default::default())).unwrap(),
        Vec::new(),
    );
    pump(
        &mut server,
        |server| (server.player_count() == 2).then_some(()),
        Duration::from_secs(5),
    )
    .expect("joined");

    #[derive(Default)]
    struct Heard {
        players: std::collections::HashMap<String, u64>,
        take_npc: Option<u64>,
        event_id: Option<u16>,
        graphs: Vec<GraphUpdate>,
    }
    let hear = |client: &asterune_net_loopback::LoopbackClient, heard: &mut Heard| {
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match decode::<ServerMessage>(&bytes) {
                Ok(
                    ServerMessage::PlayerJoined(snapshot)
                    | ServerMessage::PlayerStateChanged(snapshot),
                ) => {
                    if let Some(controlled) = snapshot.controlled {
                        heard.players.insert(snapshot.username, controlled);
                    }
                }
                Ok(ServerMessage::Schema(schema)) => {
                    heard.event_id = schema.event_id("OnServerEvent")
                }
                Ok(
                    ServerMessage::JoinData {
                        players, remotes, ..
                    }
                    | ServerMessage::JoinDataPage {
                        players, remotes, ..
                    },
                ) => {
                    if let Some(remote) = remotes
                        .iter()
                        .find(|r| r.name.value.as_deref() == Some("TakeNpc"))
                    {
                        heard.take_npc = Some(remote.id);
                    }
                    for snapshot in players {
                        if let Some(controlled) = snapshot.controlled {
                            heard.players.insert(snapshot.username, controlled);
                        }
                    }
                }
                Ok(ServerMessage::Animation { graphs, .. }) => heard.graphs.extend(graphs),
                _ => {}
            }
        }
    };
    let (mut to_alice, mut to_bob) = (Heard::default(), Heard::default());
    pump(
        &mut server,
        |_| {
            hear(&alice, &mut to_alice);
            hear(&bob, &mut to_bob);
            (to_alice.players.len() == 2
                && to_bob.players.len() == 2
                && !to_alice.graphs.is_empty()
                && !to_bob.graphs.is_empty())
            .then_some(())
        },
        Duration::from_secs(5),
    )
    .expect("both players' bodies, and the NPC's graph");
    let bodies: Vec<u64> = to_alice.players.values().copied().collect();
    for heard in [&to_alice, &to_bob] {
        let npc = &heard.graphs[0];
        assert!(
            !bodies.contains(&npc.target),
            "the NPC's graph, not a player's"
        );
        assert_eq!(npc.source, Some(GraphSource::Scene(KEY.into())));
        assert!(
            !npc.layers.is_empty() && !npc.params.is_empty(),
            "all of it the first time"
        );
    }
    let alices_body = to_bob.players["Alice"];
    assert_eq!(to_alice.players["Alice"], alices_body);
    let update = GraphUpdate {
        target: alices_body,
        slot: 0,
        source: Some(GraphSource::Scene(KEY.into())),
        params: vec![(0, 4.0)],
        layers: vec![asterune_game_protocol::LayerChange {
            layer: 0,
            state: Some(1),
            progress: 0.25,
        }],
        ended: false,
    };
    alice
        .send(
            &encode(&ClientMessage::Animation(vec![update.clone()])).unwrap(),
            Delivery::ReliableOrdered(Lane::STATE),
        )
        .unwrap();
    let relayed = pump(
        &mut server,
        |_| {
            hear(&alice, &mut to_alice);
            hear(&bob, &mut to_bob);
            to_bob
                .graphs
                .iter()
                .find(|graph| graph.target == alices_body)
                .cloned()
        },
        Duration::from_secs(3),
    )
    .expect("Bob hears Alice's graph");
    assert_eq!(relayed, update);
    let mut forged = update.clone();
    forged.target = bodies
        .iter()
        .copied()
        .find(|body| *body != alices_body)
        .unwrap();
    alice
        .send(
            &encode(&ClientMessage::Animation(vec![forged.clone()])).unwrap(),
            Delivery::ReliableOrdered(Lane::STATE),
        )
        .unwrap();
    pump(
        &mut server,
        |_| {
            hear(&alice, &mut to_alice);
            hear(&bob, &mut to_bob);
            None::<()>
        },
        Duration::from_millis(400),
    );
    assert!(
        !to_bob.graphs.contains(&forged),
        "only the controller's graph is passed on"
    );
    assert!(
        to_alice
            .graphs
            .iter()
            .all(|graph| graph.target != alices_body),
        "Alice is not sent her own body's graph"
    );
    alice
        .send(
            &encode(&ClientMessage::RemoteEvent(
                asterune_game_protocol::RemoteInvocation::event(
                    to_alice.take_npc.unwrap(),
                    to_alice.event_id.unwrap(),
                    &[],
                )
                .unwrap(),
            ))
            .unwrap(),
            Delivery::ReliableOrdered(Lane::GAMEPLAY),
        )
        .unwrap();
    pump(
        &mut server,
        |_| {
            hear(&alice, &mut to_alice);
            hear(&bob, &mut to_bob);
            to_bob
                .graphs
                .iter()
                .any(|graph| graph.target == alices_body && graph.ended)
                .then_some(())
        },
        Duration::from_secs(3),
    )
    .expect("Bob hears that Alice's body's graph ended");
    drop((alice, bob));
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn place_reports_disabled_native_scripts() {
    const GAME: &str = r#"
        local settings = game:GetService("Settings")
        settings:SetAttribute("Packages", "@asterune/character")
        settings:SetAttribute("NativesLeftOut", "character/Clips\nplayer/VRControls")
    "#;
    let root = scratch("natives-with-place");
    let place = root.join("place.astx");
    std::fs::write(
        &place,
        serialize::save_astx(&asterune_game_core::World::new().data_model.instances).unwrap(),
    )
    .unwrap();
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());
    let first = pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                let ClientEvent::Payload(bytes) = event else {
                    continue;
                };
                if let Ok(ServerMessage::PlaceContent {
                    chunk_index: 0,
                    packages,
                    natives_left_out,
                    ..
                }) = decode::<ServerMessage>(&bytes)
                {
                    return Some((packages, natives_left_out));
                }
            }
            None
        },
        Duration::from_secs(5),
    )
    .expect("the place came");
    assert_eq!(
        first.0.as_deref(),
        Some(&["@asterune/character".to_owned()][..])
    );
    assert_eq!(first.1, ["character/Clips", "player/VRControls"]);
    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn private_scene_lights_respect_audience() {
    let root = scratch("private-lights");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local replication = game:GetService("Replication")
        game:GetService("Players").PlayerAdded:Connect(function(player)
            if player.Name == "Alice" then
                task.delay(0.2, function()
                    local loot = Object.block()
                    loot.Name = "AlicesLoot"
                    loot:RemoveComponent(RigidBody)
                    replication:SetAudience(loot, { player })
                    local lamp = Instance.new("PointLight", loot)
                    lamp.Name = "AlicesLamp"
                    loot.Parent = world
                end)
            end
        end)
        local hall = Object.block()
        hall.Name = "Hall"
        hall:RemoveComponent(RigidBody)
        local lamp = Instance.new("PointLight", hall)
        lamp.Name = "HallLamp"
        hall.Parent = world
        "#,
    )
    .unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let alice = listener.connect(
        encode(&JoinedPlayer::open("Alice", Default::default())).unwrap(),
        Vec::new(),
    );
    let bob = listener.connect(
        encode(&JoinedPlayer::open("Bob", Default::default())).unwrap(),
        Vec::new(),
    );
    let lamps = |client: &asterune_net_loopback::LoopbackClient,
                 seen: &mut std::collections::BTreeSet<String>| {
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            if let Ok(ServerMessage::SceneChanged { scene, .. }) = decode::<ServerMessage>(&bytes) {
                seen.extend(scene.lights.iter().map(|light| light.name.clone()));
            }
        }
    };
    let (mut a, mut b) = (
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(a.contains("AlicesLamp") && b.contains("HallLamp")) {
        assert!(server.poll());
        lamps(&alice, &mut a);
        lamps(&bob, &mut b);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.contains("AlicesLamp") && a.contains("HallLamp"), "{a:?}");
    assert!(b.contains("HallLamp"), "{b:?}");
    let carol = listener.connect(
        encode(&JoinedPlayer::open("Carol", Default::default())).unwrap(),
        Vec::new(),
    );
    let mut c = std::collections::BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !c.contains("HallLamp") {
        assert!(server.poll());
        lamps(&bob, &mut b);
        lamps(&carol, &mut c);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(c.contains("HallLamp"), "{c:?}");
    assert!(
        !b.contains("AlicesLamp") && !c.contains("AlicesLamp"),
        "Alice's lamp is hers: {b:?} {c:?}"
    );
    drop((alice, bob, carol));
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shattered_pieces_reach_client_as_moving_bodies() {
    use asterune_game_protocol::InstanceUpdate;

    let root = scratch("destruction");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        -- Far from the player, so the server simulates the pieces (near
        -- one, automatic ownership hands them to that player's client).
        local wall = Instance.new("Object")
        wall.Name = "Wall"
        wall.Position = Vector3.new(4000, 3, 0)
        wall:AddComponent(Destructible)
        wall.Parent = world
        for x = 1, 3 do
            local piece = Object.block()
            piece.Name = "Piece" .. x
            piece:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
            piece:RemoveComponent(RigidBody)
            piece.Position = Vector3.new(3998 + x, 3, 0)
            piece.Parent = wall
        end
        local frames = 0
        game:GetService("Time").Update:Connect(function()
            frames += 1
            if frames == 30 then
                assert(wall:Shatter() == 3)
            end
        end)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());

    let mut names: std::collections::HashMap<u64, String> = std::collections::HashMap::new();
    let mut moved: std::collections::HashMap<u64, Option<u64>> = std::collections::HashMap::new();
    let mut posed: std::collections::HashMap<u64, f32> = std::collections::HashMap::new();
    let mut heard: Vec<(u64, u32)> = Vec::new();
    let pieces = |names: &std::collections::HashMap<u64, String>| -> Vec<u64> {
        names
            .iter()
            .filter(|(_, name)| name.starts_with("Piece"))
            .map(|(id, _)| *id)
            .collect()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        assert!(server.poll(), "the session ended early");
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            let Ok(message) = decode::<ServerMessage>(&bytes) else {
                continue;
            };
            names.extend(records_of(&message));
            match message {
                ServerMessage::Instances { updates, .. } => {
                    for update in updates {
                        if let InstanceUpdate::Parent { id, parent } = update {
                            moved.insert(id, parent);
                        }
                    }
                }
                ServerMessage::Breaks(breaks) => {
                    heard.extend(breaks.iter().map(|notice| (notice.object, notice.pieces)));
                }
                ServerMessage::Physics { bodies, .. } => {
                    for body in bodies {
                        posed.insert(body.body, body.transform.translation.0[1]);
                    }
                }
                _ => {}
            }
        }
        let pieces = pieces(&names);
        if pieces.len() == 3
            && !heard.is_empty()
            && pieces
                .iter()
                .all(|id| moved.contains_key(id) && posed.get(id).is_some_and(|y| *y < 2.5))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let wall = names
        .iter()
        .find(|(_, name)| *name == "Wall")
        .map(|(id, _)| *id)
        .expect("the wall reached the client");
    assert_eq!(
        heard,
        [(wall, 3)],
        "the client heard one break of three pieces"
    );
    let pieces = pieces(&names);
    assert_eq!(pieces.len(), 3, "every piece reached the client: {names:?}");
    for piece in pieces {
        let parent = moved.get(&piece).copied().flatten();
        assert!(
            parent.is_some_and(|parent| parent != wall),
            "{} left the wall on the client: {parent:?}",
            names[&piece]
        );
        let y = posed.get(&piece).copied();
        assert!(
            y.is_some_and(|y| y < 2.5),
            "{} was sent falling as a body of its own: {y:?}",
            names[&piece]
        );
    }

    drop(client);
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn owned_body_preserves_last_reported_position() {
    use asterune_game_protocol::{
        BodyMotion, CompactTransform, Quat as WireQuat, Vec3 as WireVec3,
    };
    use glam::Vec3;
    const GAME: &str = r#"
        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(64, 1, 64)
        floor.Position = Vector3.new(0, -0.5, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world
        local ball = Object.block()
        ball.Name = "Ball"
        ball.Position = Vector3.new(0, 1, 0)
        ball.Parent = world
        game:GetService("Players").PlayerAdded:Connect(function(player)
            if player.Name == "Alice" then
                ball:GetComponent(RigidBody):SetNetworkOwner(player)
            end
        end)
    "#;
    let root = scratch("owned-rest");
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let alice = listener.connect(
        encode(&JoinedPlayer::open("Alice", Default::default())).unwrap(),
        Vec::new(),
    );
    let bob = listener.connect(
        encode(&JoinedPlayer::open("Bob", Default::default())).unwrap(),
        Vec::new(),
    );

    let mut echoed = 0;
    let mut ball_id = None;
    let handed = pump(
        &mut server,
        |_| {
            while let Some(event) = alice.poll() {
                let ClientEvent::Payload(bytes) = event else {
                    continue;
                };
                let Ok(message) = decode::<ServerMessage>(&bytes) else {
                    continue;
                };
                if ball_id.is_none() {
                    ball_id = records_of(&message)
                        .into_iter()
                        .find(|(_, name)| name == "Ball")
                        .map(|(id, _)| id);
                }
                if let ServerMessage::Physics { bodies, .. } = message
                    && let Some(motion) = bodies.into_iter().find(|motion| {
                        Some(motion.body) == ball_id && motion.network_owner.is_some()
                    })
                {
                    return Some(motion);
                }
            }
            while bob.poll().is_some() {}
            None
        },
        Duration::from_secs(10),
    )
    .expect("the ball is handed to Alice");
    let start = Vec3::from_array(handed.transform.translation.0);
    let report = |position: Vec3, velocity: Vec3| BodyMotion {
        velocity: WireVec3(velocity.to_array()),
        transform: CompactTransform::from_parts(
            WireVec3(position.to_array()),
            WireQuat([0.0, 0.0, 0.0, 1.0]),
        ),
        ..handed
    };

    let rest = start + Vec3::X * 5.0;
    let mut bob_last = None;
    let mut sequence = 0u32;
    let began = Instant::now();
    let mut next_send = began;
    while began.elapsed() < Duration::from_millis(2500) {
        if Instant::now() >= next_send {
            next_send += Duration::from_millis(50);
            let t = began.elapsed().as_secs_f32().min(1.0);
            let motion = if t < 1.0 {
                report(start + Vec3::X * 5.0 * t, Vec3::X * 5.0)
            } else {
                report(rest, Vec3::ZERO)
            };
            sequence += 1;
            alice
                .send(
                    &encode(&ClientMessage::OwnedPhysics {
                        delivery: 0,
                        sequence,
                        bodies: vec![motion],
                    })
                    .unwrap(),
                    Delivery::Unreliable(Lane::GAMEPLAY),
                )
                .unwrap();
        }
        assert!(server.poll());
        while let Some(event) = alice.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            if let Ok(ServerMessage::AuthoritativeMotion { bodies, .. }) =
                decode::<ServerMessage>(&bytes)
                && bodies.iter().any(|motion| motion.body == handed.body)
            {
                echoed += 1;
            }
        }
        while let Some(event) = bob.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            if let Ok(ServerMessage::Physics { bodies, .. }) = decode::<ServerMessage>(&bytes)
                && let Some(motion) = bodies.iter().find(|motion| motion.body == handed.body)
            {
                bob_last = Some(Vec3::from_array(motion.transform.translation.0));
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(echoed, 0, "Alice was sent her own ball back");
    let bob_last = bob_last.expect("Bob hears the ball");
    assert!(
        bob_last.distance(rest) < 0.01,
        "Bob was last told the ball is at {bob_last}, Alice left it at {rest}"
    );
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stalled_client_loses_automatic_ownership() {
    use asterune_game_protocol::TickInput;
    const GAME: &str = r#"
        game:GetService("Replication"):SetSimulationSettings({ physicsAuthority = "Proximity" })
        game:GetService("Settings"):SetAttribute("Packages", "@asterune/character")
        local floor = Object.block()
        floor.Name = "Floor"
        floor:GetComponent(Geometry).Size = Vector3.new(128, 1, 128)
        floor.Position = Vector3.new(0, -0.5, 0)
        floor:RemoveComponent(RigidBody)
        floor.Parent = world
        local ball = Object.block()
        ball.Name = "Ball"
        ball.Position = Vector3.new(2, 2, 0)
        ball.Parent = world
        -- Kept rolling about the spawn, so it is always someone's to simulate.
        local Time = game:GetService("Time")
        local since = 0
        local sign = 1
        Time.Update:Connect(function(dt)
            since += dt
            if since > 0.5 then
                since = 0
                sign = -sign
                ball:GetComponent(RigidBody).LinearVelocity = Vector3.new(sign * 2, 0, 0)
            end
        end)
    "#;
    let root = scratch("stalled-owner");
    let script = root.join("game.astra");
    std::fs::write(&script, GAME).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let names = ["Alice", "Bob"];
    let clients = names.map(|name| {
        listener.connect(
            encode(&JoinedPlayer::open(name, Default::default())).unwrap(),
            Vec::new(),
        )
    });
    let mut ids: [Option<i64>; 2] = [None; 2];
    let mut objects: [Option<u64>; 2] = [None; 2];
    let mut ball = None;
    let mut owner = None;
    let mut ticks = [0u32; 2];
    let mut quiet: Option<usize> = None;
    let mut handed_away = None;
    let began = Instant::now();
    let mut next = began;
    let mut quiet_since = None;
    while began.elapsed() < Duration::from_secs(20) && handed_away.is_none() {
        assert!(server.poll());
        for (index, client) in clients.iter().enumerate() {
            while let Some(event) = client.poll() {
                let ClientEvent::Payload(bytes) = event else {
                    continue;
                };
                let Ok(message) = decode::<ServerMessage>(&bytes) else {
                    continue;
                };
                if ball.is_none() {
                    ball = records_of(&message)
                        .into_iter()
                        .find(|(_, name)| name == "Ball")
                        .map(|(id, _)| id);
                }
                let mut learn = |snapshot: &asterune_game_protocol::PlayerSnapshot| {
                    if snapshot.username == names[index] {
                        ids[index] = Some(snapshot.id);
                        if snapshot.controlled.is_some() {
                            objects[index] = snapshot.controlled;
                        }
                    }
                };
                match message {
                    ServerMessage::JoinData { players, .. }
                    | ServerMessage::JoinDataPage { players, .. } => {
                        players.iter().for_each(&mut learn);
                    }
                    ServerMessage::PlayerJoined(snapshot)
                    | ServerMessage::PlayerStateChanged(snapshot) => learn(&snapshot),
                    ServerMessage::Physics { bodies, .. } if index == 0 => {
                        if let Some(motion) = bodies.iter().find(|motion| Some(motion.body) == ball)
                        {
                            owner = motion.network_owner;
                        }
                    }
                    _ => {}
                }
            }
        }
        if Instant::now() >= next {
            next += Duration::from_millis(33);
            for (index, client) in clients.iter().enumerate() {
                let Some(object) = objects[index] else {
                    continue;
                };
                if quiet == Some(index) {
                    continue;
                }
                ticks[index] += 2;
                let inputs: Vec<TickInput> = (ticks[index] - 1..=ticks[index])
                    .map(|tick| TickInput {
                        tick,
                        direction: [0; 3],
                        flags: 0,
                        camera_yaw: 0,
                        room_step: [0; 2],
                        custom: Vec::new(),
                    })
                    .collect();
                client
                    .send(
                        &encode(&ClientMessage::Inputs {
                            delivery: 0,
                            object,
                            inputs,
                        })
                        .unwrap(),
                        Delivery::Unreliable(Lane::GAMEPLAY),
                    )
                    .unwrap();
            }
        }
        match (quiet, owner) {
            (None, Some(held)) => {
                if let Some(index) = ids.iter().position(|id| *id == Some(held)) {
                    quiet = Some(index);
                    quiet_since = Some(Instant::now());
                }
            }
            (Some(index), now_owner) if now_owner != ids[index] => {
                handed_away = quiet_since.map(|since| since.elapsed());
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(quiet.is_some(), "a player came to own the ball");
    let handed_away = handed_away.expect("the stalled owner kept the ball");
    assert!(
        handed_away < Duration::from_millis(1500),
        "taken back after {handed_away:?}"
    );
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_ball_converges_after_lost_stop() {
    use asterune_game_core::datamodel::RuntimeContext;
    use asterune_game_core::world::{MotionInbox, NetworkOwner, World};
    use asterune_server_core::{MotionInterpolation, PhysicsAuthority};
    use glam::Vec3;

    let root = scratch("shared-ball");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local replication = game:GetService("Replication")
        local ball = Object.ball({Name = "Ball", Size = Vector3.new(1, 1, 1),
            Position = Vector3.new(0, 1, 0), Parent = world})
        local body = ball:GetComponent(RigidBody)
        body.GravityScale = 0
        local joined, ticks = 0, 0
        game:GetService("Players").PlayerAdded:Connect(function(player)
            joined += 1
            local pawn = Object.block({Parent = world, Position = Vector3.new(1, 1, joined * 4)})
            pawn:AddComponent(Movement)
            player:Control(pawn)
        end)
        game:GetService("Time").Update:Connect(function()
            if joined < 2 then return end
            ticks += 1
            if ticks == 1 then
                body.LinearVelocity = Vector3.new(8, 0, 0)
            elseif ticks == 10 then
                replication:SetSimulationSettings({motionInterpolation = "Linear"})
            elseif ticks == 31 then
                body.LinearVelocity = Vector3.zero
                ball.Position = Vector3.new(4, 1, 0)
            end
        end)
    "#,
    )
    .unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..Default::default()
            },
            simulation: asterune_server_core::SimulationSettings {
                motion_rate: 30,
                ..Default::default()
            },
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let mut clients = ["Alice", "Bob"].map(|name| {
        let player = JoinedPlayer::open(name, Default::default());
        let client = listener.connect(encode(&player).unwrap(), Vec::new());
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.instances_mut().use_client_ids();
        world.set_networked(true);
        (
            client,
            world,
            MotionInbox::new(),
            NetworkOwner::Player(player.player_id),
        )
    });
    let mut ball = None;
    let mut dropped = None;
    let mut stopped = [None; 2];
    let mut moving = [false; 2];
    let mut configured = [false; 2];
    pump(
        &mut server,
        |_| {
            for (index, (client, world, inbox, local)) in clients.iter_mut().enumerate() {
                while let Some(event) = client.poll() {
                    let ClientEvent::Payload(bytes) = event else {
                        continue;
                    };
                    let message = decode::<ServerMessage>(&bytes).unwrap();
                    match message {
                        ServerMessage::Instances {
                            updates,
                            records,
                            bytes,
                            ..
                        } => {
                            let errors = world.apply_instance_updates(updates, &records, &bytes);
                            assert!(errors.is_empty(), "{errors:?}");
                            ball = ball.or_else(|| {
                                world
                                    .instances()
                                    .iter()
                                    .find(|n| n.name == "Ball")
                                    .map(|n| n.id)
                            });
                            inbox.retry(world, *local, true);
                        }
                        ServerMessage::Simulation { settings, .. } => {
                            assert_eq!(settings.physics_authority, PhysicsAuthority::Server);
                            assert_eq!(settings.motion_rate, 30);
                            configured[index] |=
                                settings.motion_interpolation == MotionInterpolation::Linear;
                            world.set_simulation_settings(settings).unwrap();
                        }
                        ServerMessage::Physics {
                            server_tick,
                            bodies,
                            ..
                        } => {
                            for motion in bodies {
                                if Some(motion.body) != ball {
                                    continue;
                                }
                                assert_eq!(motion.network_owner, None);
                                let x = motion.transform.translation.0[0];
                                moving[index] |= x > 0.5 && x < 3.5 && motion.velocity.0[0] > 7.0;
                                if x == 4.0 && motion.velocity.0[0] == 0.0 {
                                    if index == 1 && dropped.is_none() {
                                        dropped = Some(server_tick);
                                        continue;
                                    }
                                    stopped[index].get_or_insert(server_tick);
                                }
                                inbox.receive(world, *local, true, server_tick, &motion);
                            }
                        }
                        _ => {}
                    }
                }
            }
            stopped.iter().all(Option::is_some).then_some(())
        },
        Duration::from_secs(5),
    )
    .expect("both clients received the stop");
    assert_eq!(moving, [true, true]);
    assert_eq!(configured, [true, true]);
    assert_eq!(stopped[0], dropped);
    assert_eq!(stopped[1], Some(dropped.unwrap() + 2));
    let ball = ball.unwrap();
    for (_, world, _, local) in &mut clients {
        let NetworkOwner::Player(id) = *local else {
            unreachable!()
        };
        for _ in 0..60 {
            world.interpolate_remote(1.0 / 60.0, Some(id));
            world.step_owned(1.0 / 60.0, id);
        }
        let position = world.world_pose(ball).unwrap().position;
        assert!(
            position.distance(Vec3::new(4.0, 1.0, 0.0)) < 0.001,
            "{position}"
        );
    }
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn body_reports_order_independently_and_correct_owner_only() {
    use asterune_game_protocol::BodyMotion;
    let root = scratch("owner-order");
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        game:GetService("Players").PlayerAdded:Connect(function(player)
            if player.Name ~= "Alice" then return end
            for i = 1, 2 do
                local ball = Object.ball({Position = Vector3.new(0, 8, i * 5), Parent = world})
                local body = ball:GetComponent(RigidBody)
                body.GravityScale = 0
                body:SetNetworkOwner(player)
            end
        end)
    "#,
    )
    .unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..Default::default()
            },
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let alice = listener.connect(encode(&player).unwrap(), Vec::new());
    let bob = listener.connect(
        encode(&JoinedPlayer::open("Bob", Default::default())).unwrap(),
        Vec::new(),
    );
    let mut balls = std::collections::BTreeMap::new();
    pump(
        &mut server,
        |_| {
            while let Some(event) = alice.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(ServerMessage::Physics { bodies, .. }) = decode(&bytes)
                {
                    for body in bodies {
                        if body.network_owner == Some(player.player_id) {
                            balls.insert(body.body, body);
                        }
                    }
                }
            }
            (balls.len() == 2).then_some(())
        },
        Duration::from_secs(5),
    )
    .expect("both grants");
    let [a, b]: [BodyMotion; 2] = balls.into_values().collect::<Vec<_>>().try_into().unwrap();
    let send = |sequence, mut motion: BodyMotion, x| {
        motion.transform.translation.0[0] = x;
        alice
            .send(
                &encode(&ClientMessage::OwnedPhysics {
                    delivery: 0,
                    sequence,
                    bodies: vec![motion],
                })
                .unwrap(),
                Delivery::Unreliable(Lane::GAMEPLAY),
            )
            .unwrap();
    };
    send(11, b, 2.0);
    send(10, a, 1.0);
    send(9, a, -1.0);
    send(
        12,
        BodyMotion {
            topology: a.topology ^ 1,
            ..a
        },
        -0.5,
    );
    send(13, a, 1000.0);

    let mut corrected = false;
    let mut seen = [false; 2];
    pump(
        &mut server,
        |_| {
            while let Some(event) = alice.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(ServerMessage::AuthoritativeMotion { bodies, .. }) = decode(&bytes)
                {
                    for body in bodies {
                        if body.body == a.body && body.transform.translation.0[0] != 0.0 {
                            assert_eq!(body.transform.translation.0[0], 1.0);
                            corrected = true;
                        }
                    }
                }
            }
            while let Some(event) = bob.poll() {
                let ClientEvent::Payload(bytes) = event else {
                    continue;
                };
                match decode::<ServerMessage>(&bytes).unwrap() {
                    ServerMessage::AuthoritativeMotion { .. } => panic!("correction leaked to Bob"),
                    ServerMessage::Physics { bodies, .. } => {
                        for body in bodies {
                            let x = body.transform.translation.0[0];
                            seen[0] |= body.body == a.body && x == 1.0;
                            seen[1] |= body.body == b.body && x == 2.0;
                        }
                    }
                    _ => {}
                }
            }
            (corrected && seen == [true, true]).then_some(())
        },
        Duration::from_secs(5),
    )
    .expect("valid positions reached Bob and Alice got a correction");
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

struct Shore {
    world: asterune_game_core::World,
    lake: u64,
    told: usize,
    waiting: Vec<(u64, std::sync::Arc<[u8]>)>,
}

impl Shore {
    fn of(place: &std::path::Path, lake: u64) -> Self {
        let arena = serialize::load_astx(&std::fs::read(place).unwrap()).unwrap();
        Self {
            world: asterune_game_core::World::from_instance_arena(
                asterune_game_core::datamodel::RuntimeContext::Client,
                arena,
            )
            .unwrap(),
            lake,
            told: 0,
            waiting: Vec::new(),
        }
    }

    fn receive(&mut self, client: &impl ClientTransport) {
        while let Some(event) = client.poll() {
            let ClientEvent::Payload(bytes) = event else {
                continue;
            };
            match decode::<ServerMessage>(&bytes) {
                Ok(ServerMessage::TerrainTiles { tiles, .. }) => {
                    let terrain = self.world.terrain_mut().unwrap();
                    terrain.field.apply_tiles(&tiles).unwrap();
                }
                Ok(ServerMessage::Water { bodies, .. }) => {
                    self.told += bodies.len();
                    let bodies = bodies.into_iter().map(|(id, told)| (id, told.into()));
                    self.waiting.extend(bodies);
                }
                _ => {}
            }
        }
        self.world.sync_waters(0.0, 0.0);
        let waters = self.world.waters_mut();
        self.waiting
            .retain(|(id, told)| !waters.take_news(*id, std::sync::Arc::clone(told)));
    }

    fn level(&self) -> f32 {
        let body = self.world.waters().body(self.lake);
        body.map_or(f32::NAN, |body| body.surface.level)
    }
}

#[test]
fn late_joiners_receive_matching_live_water_state() {
    use asterune_game_core::instance::object::{BuiltinComponent, Water, WaterForm};
    use asterune_game_core::world_api::Object;
    use glam::{IVec2, Vec3};

    let root = scratch("live-water");
    let place = root.join("place.astx");
    let mut world = asterune_game_core::World::new();
    let field = &mut world.terrain_mut().unwrap().field;
    asterune_game_core::terrain::landscape::flat(
        field,
        IVec2::splat(-32),
        IVec2::splat(32),
        0.0,
        asterune_game_core::instance::terrain::TerrainMaterial::GRASS,
    );
    let lake = world.spawn(Object::empty().at(Vec3::new(0.0, -2.0, 0.0)));
    let water = Water {
        form: WaterForm::Lake,
        live: true,
        ..Water::default()
    };
    let _ = world
        .instances_mut()
        .add_builtin(lake, BuiltinComponent::Water(water));
    std::fs::write(&place, serialize::save_astx(world.instances()).unwrap()).unwrap();
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        r#"
        local Air = Enum.Material.Air
        world.Terrain:FillBall(Vector3.new(0, 0, 0), 8, Air)
        world.Terrain:FillBall(Vector3.new(20, -4, 0), 7, Air)
        task.wait(1)
        world.Terrain:FillBall(Vector3.new(10.5, -3, 0), 4.5, Air)
        "#,
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let join = |name: &str| {
        let player = JoinedPlayer::open(name, Default::default());
        listener.connect(encode(&player).unwrap(), Vec::new())
    };
    let first = join("Alice");
    let mut here = Shore::of(&place, lake);
    let started = Instant::now();
    while here.level() > -3.0 || here.level().is_nan() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{}",
            here.level()
        );
        assert!(server.poll(), "the session ended early");
        here.receive(&first);
        std::thread::sleep(Duration::from_millis(2));
    }

    let second = join("Bob");
    let mut late = Shore::of(&place, lake);
    let started = Instant::now();
    while late.told == 0 || (late.level() - here.level()).abs() > 0.05 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{} {}",
            late.level(),
            here.level()
        );
        assert!(server.poll(), "the session ended early");
        here.receive(&first);
        late.receive(&second);
        std::thread::sleep(Duration::from_millis(2));
    }

    drop((first, second));
    server.shutdown(Duration::from_secs(5)).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
