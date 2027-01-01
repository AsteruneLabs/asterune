use std::time::{Duration, Instant};

use asterune_game_core::serialize;
use asterune_game_protocol::encode;
use asterune_net_loopback::LoopbackServer;
use asterune_server_core::{JoinedPlayer, PlaceSource, Server, ServerOptions};

fn scratch(tag: &str) -> std::path::PathBuf {
    asterune_testkit::scratch(&format!("server-native-{tag}"))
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

#[derive(serde::Serialize, serde::Deserialize)]
struct Ticks(u32);

fn count_ticks(mut ticks: asterune_game_core::native::ResMut<Ticks>) {
    ticks.0 += 1;
}

fn ticking_game(app: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
    app.insert_snapshot_resource("test.Ticks", Ticks(0));
    app.add_system(
        "test.count",
        asterune_game_core::native::Stage::BeforeSimulation,
        count_ticks,
    )?;
    Ok(())
}

fn read_snapshot(bytes: &[u8]) -> (u32, usize) {
    let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(bytes).unwrap();
    let (world, _) = asterune_game_core::World::restore(
        snapshot,
        asterune_game_core::schedule::Role::Server,
        &[],
        ticking_game,
    )
    .unwrap();
    let ticks = world
        .native()
        .unwrap()
        .resources()
        .get::<Ticks>()
        .unwrap()
        .0;
    let players = characters_of(&world).len();
    (ticks, players)
}

fn characters_in(bytes: &[u8]) -> Vec<(i64, asterune_game_core::instance::InstanceId)> {
    let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(bytes).unwrap();
    let (world, _) = asterune_game_core::World::restore(
        snapshot,
        asterune_game_core::schedule::Role::Server,
        &[],
        ticking_game,
    )
    .unwrap();
    characters_of(&world)
}

fn characters_of(
    world: &asterune_game_core::World,
) -> Vec<(i64, asterune_game_core::instance::InstanceId)> {
    let mut bodies: Vec<_> = world
        .instances()
        .iter()
        .filter_map(
            |node| match world.instances().attribute(node.id, "CharacterOf")? {
                asterune_game_core::reflection::Variant::Float(player) => {
                    Some((*player as i64, node.id))
                }
                asterune_game_core::reflection::Variant::Int(player) => Some((*player, node.id)),
                _ => None,
            },
        )
        .collect();
    bodies.sort();
    bodies
}

#[test]
fn server_rebuild_preserves_game_and_reconnects_players() {
    let root = scratch("native-restore");
    let place = root.join("place.astx");
    let mut arena = asterune_game_core::World::new().data_model.instances;
    let world_root = arena
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::World)
        .unwrap()
        .id;
    let floor = arena.allocate(
        asterune_game_core::instance::ClassId::Object,
        "Floor",
        asterune_game_core::instance::InstanceComponent::None,
    );
    arena.set_parent(floor, Some(world_root)).unwrap();
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let options = |restore: Option<Vec<u8>>| ServerOptions {
        place: PlaceSource {
            place_path: Some(place.display().to_string()),
            ..PlaceSource::default()
        },
        max_players: 4,
        native: Some(ticking_game),
        restore,
        ..ServerOptions::default()
    };
    let join = |listener: &asterune_net_loopback::LoopbackListener, name: &str| {
        listener.connect(
            encode(&JoinedPlayer::open(name, Default::default())).unwrap(),
            Vec::new(),
        )
    };

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(options(None), Box::new(transport)).unwrap();
    let _alice = join(&listener, "Alice");
    assert!(
        pump(
            &mut server,
            |server| (server.player_count() == 1).then_some(()),
            Duration::from_secs(5)
        )
        .is_some(),
        "Alice joined"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        let _ = pump(&mut server, |_| None::<()>, Duration::from_millis(100));
        let snapshot = server.snapshot(Duration::from_secs(5)).unwrap();
        let (ticks, players) = read_snapshot(&snapshot);
        if (ticks >= 10 && players == 1) || Instant::now() > deadline {
            break snapshot;
        }
    };
    let (ticks_before, players_before) = read_snapshot(&first);
    assert!(ticks_before >= 10, "the game ticked ({ticks_before})");
    assert_eq!(players_before, 1, "Alice has her character in the snapshot");
    server.shutdown(Duration::from_secs(5)).unwrap();

    let alice_before = characters_in(&first);
    assert_eq!(alice_before.len(), 1);

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(options(Some(first.clone())), Box::new(transport)).unwrap();
    let restored = server.snapshot(Duration::from_secs(5)).unwrap();
    let (ticks_after, _) = read_snapshot(&restored);
    assert!(
        ticks_after >= ticks_before,
        "the game's ticks carried on ({ticks_before} then {ticks_after})"
    );
    assert_eq!(
        characters_in(&restored),
        alice_before,
        "Alice's character is kept for her, under her player"
    );
    let _alice = join(&listener, "Alice");
    assert!(
        pump(
            &mut server,
            |server| (server.player_count() == 1).then_some(()),
            Duration::from_secs(5)
        )
        .is_some(),
        "Alice rejoined the restored server"
    );
    let rejoined = server.snapshot(Duration::from_secs(5)).unwrap();
    assert_eq!(
        characters_in(&rejoined),
        alice_before,
        "she carries on with the same character, not a second one"
    );
    server.shutdown(Duration::from_secs(5)).unwrap();

    let transport = LoopbackServer::new();
    let mut server = Server::start(
        ServerOptions {
            rejoin_patience: Duration::from_millis(100),
            ..options(Some(first))
        },
        Box::new(transport),
    )
    .unwrap();
    let gone = pump(
        &mut server,
        |server| {
            let snapshot = server.snapshot(Duration::from_secs(5)).ok()?;
            characters_in(&snapshot).is_empty().then_some(())
        },
        Duration::from_secs(5),
    );
    assert!(gone.is_some(), "a player who did not rejoin left");
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    step: u32,
    cursor: u64,
    answers: Vec<serde_json::Value>,
}

fn save_and_load(
    mut scene: asterune_game_core::native::WorldEdit,
    mut saved: asterune_game_core::native::ResMut<Saved>,
) -> asterune_game_core::native::Result {
    saved.step += 1;
    match saved.step {
        1 => {
            scene.data_store_set("Scores", "alice", serde_json::json!(41));
        }
        2 => {
            scene.data_store_increment("Scores", "alice", 1);
        }
        3 => {
            scene.data_store_get("Scores", "alice");
        }
        _ => {}
    }
    let (results, cursor) = scene.data_store_results_since(saved.cursor);
    saved.cursor = cursor;
    for result in results {
        match result.result {
            Ok(asterune_game_core::session::DataStoreResponse::Value { value, .. }) => {
                saved.answers.push(value)
            }
            other => panic!("unexpected answer {other:?}"),
        }
    }
    Ok(())
}

fn saving_game(app: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
    app.insert_snapshot_resource("test.Saved", Saved::default());
    app.add_system(
        "test.save",
        asterune_game_core::native::Stage::BeforeSimulation,
        save_and_load,
    )?;
    Ok(())
}

#[test]
fn rust_server_persists_in_session_store() {
    let root = scratch("data-store");
    let place = root.join("place.astx");
    let arena = asterune_game_core::World::new().data_model.instances;
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let transport = LoopbackServer::new();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            native: Some(saving_game),
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let answers = pump(
        &mut server,
        |server| {
            let bytes = server.snapshot(Duration::from_secs(5)).ok()?;
            let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes).ok()?;
            let (world, _) = asterune_game_core::World::restore(
                snapshot,
                asterune_game_core::schedule::Role::Server,
                &[],
                saving_game,
            )
            .ok()?;
            let saved = world.native()?.resources().get::<Saved>()?;
            (saved.answers.len() >= 3).then(|| saved.answers.clone())
        },
        Duration::from_secs(10),
    )
    .expect("the store answered");
    assert_eq!(
        answers[..3],
        [
            serde_json::json!(41),
            serde_json::json!(42),
            serde_json::json!(42)
        ]
    );
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Fetched {
    asked: bool,
    cursor: u64,
    answer: Option<String>,
}

fn fetch(
    mut scene: asterune_game_core::native::WorldEdit,
    mut fetched: asterune_game_core::native::ResMut<Fetched>,
) -> asterune_game_core::native::Result {
    if !fetched.asked {
        fetched.asked = true;
        let mut http = scene.http()?;
        http.set_http_enabled(true)?;
        http.request(asterune_game_core::world_api::HttpRequest::get(
            "http://127.0.0.1:9/private",
        ))?;
    }
    let (results, cursor) = scene.http_results_since(fetched.cursor);
    fetched.cursor = cursor;
    for result in results {
        fetched.answer = Some(match result.result {
            Ok(response) => format!("ok {}", response.status_code),
            Err(error) => format!("refused {error}"),
        });
    }
    Ok(())
}

fn fetching_game(app: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
    app.insert_snapshot_resource("test.Fetched", Fetched::default());
    app.add_system(
        "test.fetch",
        asterune_game_core::native::Stage::BeforeSimulation,
        fetch,
    )?;
    Ok(())
}

#[test]
fn rust_server_http_uses_session_egress() {
    let tokio = tokio::runtime::Runtime::new().unwrap();
    let _inside = tokio.enter();
    let root = scratch("http");
    let place = root.join("place.astx");
    let arena = asterune_game_core::World::new().data_model.instances;
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let transport = LoopbackServer::new();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            native: Some(fetching_game),
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let answer = pump(
        &mut server,
        |server| {
            let bytes = server.snapshot(Duration::from_secs(5)).ok()?;
            let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes).ok()?;
            let (world, _) = asterune_game_core::World::restore(
                snapshot,
                asterune_game_core::schedule::Role::Server,
                &[],
                fetching_game,
            )
            .ok()?;
            world.native()?.resources().get::<Fetched>()?.answer.clone()
        },
        Duration::from_secs(10),
    )
    .expect("the request was answered");
    assert!(answer.starts_with("refused"), "{answer}");
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Pinger {
    remote:
        Option<asterune_game_core::world_api::Handle<asterune_game_core::world_api::RemoteEvent>>,
    ticks: u32,
}

fn ping(
    mut scene: asterune_game_core::native::WorldEdit,
    mut pinger: asterune_game_core::native::ResMut<Pinger>,
) -> asterune_game_core::native::Result {
    let remote = match pinger.remote {
        Some(remote) => remote,
        None => {
            let shared = scene
                .read()
                .service(asterune_game_core::instance::ClassId::Shared)
                .expect("a Shared service");
            let remote: asterune_game_core::world_api::Handle<
                asterune_game_core::world_api::RemoteEvent,
            > = scene.create(shared)?;
            scene.set_name(remote, "Ping")?;
            pinger.remote = Some(remote);
            remote
        }
    };
    pinger.ticks += 1;
    if pinger.ticks.is_multiple_of(10) {
        scene.fire_all_clients(
            remote,
            vec![asterune_game_protocol::RemoteValue::Number(f64::from(
                pinger.ticks,
            ))],
        )?;
    }
    Ok(())
}

fn pinging_game(app: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
    app.insert_snapshot_resource("test.Pinger", Pinger::default());
    app.add_system(
        "test.ping",
        asterune_game_core::native::Stage::BeforeSimulation,
        ping,
    )?;
    Ok(())
}

#[test]
fn rust_server_remote_event_reaches_clients() {
    use asterune_game_protocol::{ServerMessage, decode};
    use asterune_net::{ClientEvent, ClientTransport};

    let root = scratch("remotes");
    let place = root.join("place.astx");
    let arena = asterune_game_core::World::new().data_model.instances;
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            native: Some(pinging_game),
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let client = listener.connect(
        encode(&JoinedPlayer::open("Alice", Default::default())).unwrap(),
        Vec::new(),
    );
    let heard = pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(ServerMessage::RemoteEvent(invocation)) = decode(&bytes)
                {
                    return Some(invocation);
                }
            }
            None
        },
        Duration::from_secs(10),
    )
    .expect("the client heard the server's event");
    assert!(matches!(
        heard.arguments.first(),
        Some(asterune_game_protocol::RemoteValue::Number(_))
    ));
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Adder {
    remote: Option<
        asterune_game_core::world_api::Handle<asterune_game_core::world_api::RemoteFunction>,
    >,
    cursor: u64,
}

fn add(
    mut scene: asterune_game_core::native::WorldEdit,
    mut adder: asterune_game_core::native::ResMut<Adder>,
) -> asterune_game_core::native::Result {
    if adder.remote.is_none() {
        let shared = scene
            .read()
            .service(asterune_game_core::instance::ClassId::Shared)
            .expect("a Shared service");
        let remote: asterune_game_core::world_api::Handle<
            asterune_game_core::world_api::RemoteFunction,
        > = scene.create(shared)?;
        scene.set_name(remote, "Add")?;
        scene.answer_invocations(remote);
        adder.remote = Some(remote);
    }
    let (calls, cursor) = scene.invocations_since(adder.cursor);
    adder.cursor = cursor;
    for call in calls {
        let sum: f64 = call
            .arguments
            .iter()
            .filter_map(|value| match value {
                asterune_game_protocol::RemoteValue::Number(number) => Some(*number),
                _ => None,
            })
            .sum();
        scene.answer(
            call.call,
            Ok(vec![
                asterune_game_protocol::RemoteValue::Number(sum),
                "sum".into(),
                "done".into(),
            ]),
        );
    }
    Ok(())
}

fn adding_game(app: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
    app.insert_snapshot_resource("test.Adder", Adder::default());
    app.add_system(
        "test.add",
        asterune_game_core::native::Stage::BeforeSimulation,
        add,
    )?;
    Ok(())
}

#[test]
fn rust_server_answers_remote_function() {
    use asterune_game_protocol::replication::SchemaManifest;
    use asterune_game_protocol::{
        ClientMessage, RemoteInvocation, RemoteValue, ServerMessage, decode,
    };
    use asterune_net::{ClientEvent, ClientTransport, Delivery, Lane};

    let root = scratch("invoke");
    let place = root.join("place.astx");
    let arena = asterune_game_core::World::new().data_model.instances;
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: 4,
            native: Some(adding_game),
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let player = JoinedPlayer::open("Alice", Default::default());
    let client = listener.connect(encode(&player).unwrap(), Vec::new());
    let remote = pump(
        &mut server,
        |server| {
            while client.poll().is_some() {}
            if server.player_count() == 0 {
                return None;
            }
            let bytes = server.snapshot(Duration::from_secs(5)).ok()?;
            let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes).ok()?;
            let (world, _) = asterune_game_core::World::restore(
                snapshot,
                asterune_game_core::schedule::Role::Server,
                &[],
                adding_game,
            )
            .ok()?;
            world.native()?.resources().get::<Adder>()?.remote
        },
        Duration::from_secs(10),
    )
    .expect("the game made its remote");
    let _ = pump(
        &mut server,
        |_| {
            while client.poll().is_some() {}
            None::<()>
        },
        Duration::from_millis(300),
    );
    let event_id = SchemaManifest::default()
        .event_id("OnServerInvoke")
        .unwrap();
    let call = ClientMessage::RemoteFunction(RemoteInvocation {
        instance_id: remote.id(),
        event_id,
        call_id: 7,
        arguments: vec![RemoteValue::Number(40.0), RemoteValue::Number(2.0)],
    });
    client
        .send(
            &encode(&call).unwrap(),
            Delivery::ReliableOrdered(Lane::GAMEPLAY),
        )
        .unwrap();
    let answer = pump(
        &mut server,
        |_| {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(ServerMessage::RemoteFunctionResult { call_id: 7, result }) =
                        decode(&bytes)
                {
                    return Some(result);
                }
            }
            None
        },
        Duration::from_secs(10),
    )
    .expect("the server answered");
    let mut strings = asterune_game_protocol::replication::SharedStringDictionary::default();
    let answer = answer.map(|values| {
        values
            .iter()
            .map(|value| strings.decode_value(value))
            .collect::<Result<Vec<_>, _>>()
    });
    let texts = |values: Vec<RemoteValue>| -> Vec<Option<String>> {
        values
            .into_iter()
            .map(|value| match value {
                RemoteValue::String(text) => text.value,
                other => Some(format!("{other:?}")),
            })
            .collect()
    };
    assert_eq!(
        answer.map(|decoded| decoded.map(texts)),
        Ok(Ok(vec![
            Some("Number(42.0)".to_owned()),
            Some("sum".to_owned()),
            Some("done".to_owned())
        ]))
    );
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Hovers {
    near: u64,
    far: u64,
    players: usize,
    heard: Vec<(u64, bool)>,
}

fn build_buttons(
    mut scene: asterune_game_core::native::WorldEdit,
    mut hovers: asterune_game_core::native::ResMut<Hovers>,
) -> asterune_game_core::native::Result {
    use asterune_game_core::world_api::{Clickable, Object};
    let root = scene.world_root();
    let mut button = |z: f32| -> Result<u64, asterune_game_core::world_api::WorldError> {
        let at = glam::Vec3::new(0.0, 0.0, z);
        let button = scene.spawn(Object::block().anchored().at(at), root)?;
        scene
            .object_mut(button)?
            .add_component::<Clickable>()?
            .set_max_activation_distance(1000.0)?;
        Ok(button.id())
    };
    hovers.near = button(20.0)?;
    hovers.far = button(5000.0)?;
    Ok(())
}

fn hear_hovers(
    clicks: asterune_game_core::native::Events<asterune_game_core::world_api::ClickEvent>,
    scene: asterune_game_core::native::WorldRead,
    mut hovers: asterune_game_core::native::ResMut<Hovers>,
) -> asterune_game_core::native::Result {
    use asterune_game_core::world_api::ClickKind;
    hovers.players = scene.players().len();
    for click in &clicks {
        if click.kind != ClickKind::Click {
            hovers
                .heard
                .push((click.object, click.kind == ClickKind::HoverEnter));
        }
    }
    Ok(())
}

fn hovering_game(app: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
    app.insert_snapshot_resource("test.Hovers", Hovers::default());
    app.add_startup_systems(build_buttons)?;
    app.add_systems(asterune_game_core::native::Stage::Events, hear_hovers)?;
    Ok(())
}

fn hovers_in(server: &mut Server) -> Option<Hovers> {
    let bytes = server.snapshot(Duration::from_secs(5)).ok()?;
    let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes).ok()?;
    let (world, _) = asterune_game_core::World::restore(
        snapshot,
        asterune_game_core::schedule::Role::Server,
        &[],
        hovering_game,
    )
    .ok()?;
    let hovers = world.native()?.resources().get::<Hovers>()?;
    Some(Hovers {
        heard: hovers.heard.clone(),
        ..*hovers
    })
}

#[test]
fn server_hover_requires_target_in_range() {
    use asterune_game_protocol::ClientMessage;
    use asterune_net::{ClientTransport, Delivery, Lane};
    let root = scratch("hover");
    let place = root.join("place.astx");
    let arena = asterune_game_core::World::new().data_model.instances;
    std::fs::write(&place, serialize::save_astx(&arena).unwrap()).unwrap();
    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            native: Some(hovering_game),
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let alice = listener.connect(
        encode(&JoinedPlayer::open("Alice", Default::default())).unwrap(),
        Vec::new(),
    );
    let point_at = |part_id: Option<u64>| {
        alice
            .send(
                &encode(&ClientMessage::HoverPart { part_id }).unwrap(),
                Delivery::ReliableOrdered(Lane::GAMEPLAY),
            )
            .unwrap();
    };
    let patience = Duration::from_secs(10);
    let ready = pump(
        &mut server,
        |server| hovers_in(server).filter(|hovers| hovers.near != 0 && hovers.players == 1),
        patience,
    )
    .expect("Alice joined");
    let heard_after = |server: &mut Server, count: usize| {
        pump(
            server,
            |server| {
                hovers_in(server)
                    .map(|hovers| hovers.heard)
                    .filter(|heard| heard.len() >= count)
            },
            patience,
        )
        .expect("the hover was heard")
    };
    point_at(Some(ready.far));
    let _ = pump(&mut server, |_| None::<()>, Duration::from_millis(300));
    point_at(Some(ready.near));
    assert_eq!(heard_after(&mut server, 1), [(ready.near, true)]);
    point_at(None);
    assert_eq!(
        heard_after(&mut server, 2),
        [(ready.near, true), (ready.near, false)]
    );
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}
