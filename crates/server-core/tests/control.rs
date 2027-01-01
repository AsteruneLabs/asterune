use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asterune_game_protocol::{
    ClientMessage, RemoteInvocation, RemoteValue, ServerMessage, decode, encode,
};
use asterune_net::{ClientEvent, ClientTransport, Delivery, Lane};
use asterune_net_loopback::{LoopbackClient, LoopbackListener, LoopbackServer};
use asterune_server_core::{
    Admission, ControlError, JoinAttempt, JoinPolicy, JoinedPlayer, PlaceSource, PlayerEntry,
    PluginContext, RateLimit, RateLimits, Refusal, Reply, Server, ServerOptions, ServerPlugin,
    TokenAuthority,
};

const GAME: &str = r#"
    game:GetService("Players").PlayerAdded:Connect(function(player)
        local pawn = Object.block({ Parent = world })
        pawn.Name = "Pawn"
        pawn:RemoveComponent(RigidBody)
        pawn.Position = Vector3.new(0, 5, 0)
        player:Control(pawn)
    end)
"#;

fn verified_joins() -> JoinPolicy {
    struct Unasked;
    impl TokenAuthority for Unasked {
        fn authorize(
            &self,
            _: String,
            _: Option<String>,
            _: std::net::SocketAddr,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<Admission, Refusal>> + Send>> {
            unreachable!("a loopback client brings no token")
        }
    }
    JoinPolicy::Token(Arc::new(Unasked))
}

struct Session {
    server: Server,
    listener: LoopbackListener,
    root: std::path::PathBuf,
}

impl Session {
    fn start(tag: &str, options: ServerOptions) -> Self {
        Self::with_game(tag, options, GAME)
    }

    fn with_game(tag: &str, options: ServerOptions, game: &str) -> Self {
        let root = asterune_testkit::scratch(&format!("server-control-{tag}"));
        let script = root.join("game.astra");
        std::fs::write(&script, game).unwrap();
        let transport = LoopbackServer::new();
        let listener = transport.listener();
        let server = Server::start(
            ServerOptions {
                place: PlaceSource {
                    script_path: Some(script.display().to_string()),
                    ..PlaceSource::default()
                },
                ..options
            },
            Box::new(transport),
        )
        .unwrap();
        Self {
            server,
            listener,
            root,
        }
    }

    fn connect(&self, name: &str) -> Client {
        let player = JoinedPlayer::open(name, Default::default());
        Client {
            id: player.player_id,
            link: self.listener.connect(encode(&player).unwrap(), Vec::new()),
            heard: Vec::new(),
            ended: None,
        }
    }

    fn join(&mut self, name: &str) -> Client {
        let before = self.server.player_count();
        let client = self.connect(name);
        self.until(|server| (server.player_count() > before).then_some(()));
        client
    }

    fn until<T>(&mut self, mut want: impl FnMut(&mut Server) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            assert!(self.server.poll(), "the session ended early");
            if let Some(found) = want(&mut self.server) {
                return found;
            }
            self.server.wait(Duration::from_millis(5));
        }
        panic!("nothing came in ten seconds");
    }

    fn answer<T>(&mut self, mut reply: Reply<T>) -> Result<T, ControlError> {
        self.until(|_| reply.try_take())
    }

    fn players_once(
        &mut self,
        ready: impl Fn(&[asterune_server_core::PlayerInfo]) -> bool,
    ) -> Vec<asterune_server_core::PlayerInfo> {
        let control = self.server.control();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let players = self.answer(control.players()).unwrap();
            if ready(&players) {
                return players;
            }
            assert!(
                Instant::now() < deadline,
                "the players never settled: {players:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn finish(self) {
        self.server.shutdown(Duration::from_secs(5)).unwrap();
        std::fs::remove_dir_all(self.root).unwrap();
    }
}

struct Client {
    id: i64,
    link: LoopbackClient,
    heard: Vec<ServerMessage>,
    ended: Option<String>,
}

impl Client {
    fn drain(&mut self) {
        while let Some(event) = self.link.poll() {
            match event {
                ClientEvent::Payload(bytes) => {
                    if let Ok(message) = decode::<ServerMessage>(&bytes) {
                        self.heard.push(message);
                    }
                }
                ClientEvent::Disconnected { reason } => self.ended = Some(reason),
                ClientEvent::Connected { .. } => {}
            }
        }
    }

    fn notices(&mut self) -> Vec<String> {
        self.drain();
        self.heard
            .iter()
            .filter_map(|message| match message {
                ServerMessage::Notice { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    fn error(&mut self) -> Option<(String, String)> {
        self.drain();
        self.heard.iter().find_map(|message| match message {
            ServerMessage::Error { code, message } => Some((code.clone(), message.clone())),
            _ => None,
        })
    }

    fn remote(&mut self, name: &str) -> Option<(u64, u16, Delivery)> {
        self.drain();
        let endpoint = self.heard.iter().find_map(|msg| match msg {
            ServerMessage::JoinData { remotes, .. }
            | ServerMessage::JoinDataPage { remotes, .. } => remotes
                .iter()
                .find(|r| r.name.value.as_deref() == Some(name)),
            _ => None,
        })?;
        let event = self.heard.iter().find_map(|msg| match msg {
            ServerMessage::Schema(schema) => schema.event_id("OnServerEvent"),
            _ => None,
        })?;
        Some((endpoint.id, event, endpoint.qos.delivery()))
    }

    fn events(&mut self, id: u64) -> Vec<Vec<RemoteValue>> {
        self.drain();
        self.heard
            .iter()
            .filter_map(|msg| match msg {
                ServerMessage::RemoteEvent(event) if event.instance_id == id => {
                    Some(event.event_arguments().unwrap())
                }
                _ => None,
            })
            .collect()
    }
}

#[test]
fn control_lists_messages_and_kicks() {
    let mut session = Session::start("kick", ServerOptions::default());
    let control = session.server.control();
    let mut alice = session.join("Alice");
    let mut bob = session.join("Bob");

    let players = session.answer(control.players()).unwrap();
    let mut names: Vec<&str> = players
        .iter()
        .map(|player| player.username.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Alice", "Bob"]);
    let alice_info = players
        .iter()
        .find(|player| player.player_id == alice.id)
        .unwrap();
    assert!(alice_info.controlled.is_some(), "the game gave them a pawn");
    assert_eq!(alice_info.position, Some([0.0, 5.0, 0.0]));

    session
        .answer(control.message(None, "Server restarts soon"))
        .unwrap();
    session
        .answer(control.message(Some(alice.id), "Just you"))
        .unwrap();
    session.until(|_| (alice.notices().len() == 2 && !bob.notices().is_empty()).then_some(()));
    assert_eq!(alice.notices(), ["Server restarts soon", "Just you"]);
    assert_eq!(bob.notices(), ["Server restarts soon"]);
    assert_eq!(
        session.answer(control.message(Some(424242), "anyone?")),
        Err(ControlError::NoSuchPlayer(424242))
    );
    assert!(matches!(
        session.answer(control.message(None, "   ")),
        Err(ControlError::Refused(_))
    ));

    session
        .answer(control.kick(bob.id, "Take a break"))
        .unwrap();
    assert_eq!(
        session.server.player_count(),
        1,
        "the endpoint lets them go at once"
    );
    session.until(|_| bob.error());
    assert_eq!(
        bob.error(),
        Some(("kicked".to_owned(), "Take a break".to_owned()))
    );
    session.until(|_| {
        bob.drain();
        bob.ended.clone()
    });
    let remaining = session.players_once(|players| players.len() == 1);
    assert_eq!(remaining[0].player_id, alice.id, "the game heard Bob leave");
    assert_eq!(
        session.answer(control.kick(bob.id, "again")),
        Err(ControlError::NoSuchPlayer(bob.id))
    );
    session.join("Bob");
    assert_eq!(session.server.player_count(), 2);
    session.finish();
}

#[test]
fn plugin_rechecks_admission_on_reconnect() {
    struct Access(Arc<Mutex<Option<i64>>>);

    impl ServerPlugin for Access {
        fn admit(
            &mut self,
            attempt: &JoinAttempt,
            _: &mut PluginContext<'_>,
        ) -> Result<(), Refusal> {
            if *self.0.lock().unwrap() == Some(attempt.player_id) {
                Err(Refusal::new("suspended", "Contact the host"))
            } else {
                Ok(())
            }
        }
    }

    let suspended = Arc::new(Mutex::new(None));
    let mut session = Session::start(
        "access",
        ServerOptions {
            plugins: vec![Box::new(Access(Arc::clone(&suspended)))],
            ..Default::default()
        },
    );
    let control = session.server.control();
    let alice = session.join("Alice");
    *suspended.lock().unwrap() = Some(alice.id);
    session.answer(control.kick(alice.id, "Review")).unwrap();

    let mut retry = session.connect("Alice");
    assert_eq!(
        session.until(|_| retry.error()),
        ("suspended".into(), "Contact the host".into())
    );
    assert_eq!(session.server.player_count(), 0);
    session.join("Bob");

    *suspended.lock().unwrap() = None;
    session.join("Alice");
    assert_eq!(session.server.player_count(), 2);
    session.finish();
}

#[test]
fn blob_request_costs_one_record() {
    let mut session = Session::start(
        "blob-budget",
        ServerOptions {
            rate_limits: RateLimits {
                record: RateLimit::new(0.1, 1.0),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let mut alice = session.join("Alice");
    let blob = (0, [42; 16]);
    let request = encode(&ClientMessage::BlobRequest { blobs: vec![blob] }).unwrap();
    for _ in 0..2 {
        alice
            .link
            .send(&request, Delivery::ReliableOrdered(Lane::CONTROL))
            .unwrap();
    }
    session.until(|_| {
        alice.drain();
        alice.heard.iter().any(|msg| {
            matches!(msg, ServerMessage::Blob { blob: id, chunk_count: 0, .. } if *id == blob)
        }).then_some(())
    });
    assert_eq!(
        session
            .server
            .metrics()
            .records_rate_limited
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    session.finish();
}

#[test]
fn operator_limits_and_info() {
    let mut session = Session::start(
        "limits",
        ServerOptions {
            game_name: "Limits".into(),
            max_players: 4,
            ..ServerOptions::default()
        },
    );
    let control = session.server.control();
    session.join("Alice");

    session.answer(control.set_max_players(1)).unwrap();
    let mut bob = session.connect("Bob");
    session.until(|_| bob.error());
    assert_eq!(
        bob.error(),
        Some((
            "server_full".to_owned(),
            "This game server is full".to_owned()
        ))
    );
    assert!(matches!(
        session.answer(control.set_max_players(0)),
        Err(ControlError::Refused(_))
    ));

    session.answer(control.set_max_players(8)).unwrap();
    session.answer(control.set_joinable(false)).unwrap();
    let mut carol = session.connect("Carol");
    session.until(|_| carol.error());
    assert_eq!(carol.error().unwrap().0, "not_joinable");

    let info = session.answer(control.info()).unwrap();
    assert_eq!(info.game_name, "Limits");
    assert_eq!(info.players, 1);
    assert_eq!(info.max_players, 8);
    assert!(!info.joinable);
    assert!(info.game_joinable);
    assert!(info.tick > 0);
    assert_eq!(info.tick_rate, 60);
    assert!(!info.server_id.is_empty());

    assert!(!session.server.stop_requested());
    session.answer(control.stop()).unwrap();
    assert!(session.server.stop_requested());
    session.finish();
}

#[test]
fn teleport_rejects_prior_owner_reports() {
    let mut session = Session::with_game(
        "teleport-owned",
        ServerOptions::default(),
        r#"
        game:GetService("Players").PlayerAdded:Connect(function(player)
            local car = Object.block({Parent = world})
            car.Position = Vector3.new(0, 5, 0)
            car:GetComponent(RigidBody).GravityScale = 0
            player:Control(car)
        end)
    "#,
    );
    let control = session.server.control();
    let mut alice = session.join("Alice");
    let grant = |alice: &mut Client, previous: Option<u32>| {
        alice.drain();
        alice.heard.iter().find_map(|message| {
            let ServerMessage::Physics { bodies, .. } = message else {
                return None;
            };
            bodies
                .iter()
                .find(|body| body.network_owner == Some(alice.id) && Some(body.epoch) != previous)
                .copied()
        })
    };
    let old = session.until(|_| grant(&mut alice, None));
    session
        .answer(control.teleport(alice.id, [1.0, 5.0, 0.0]))
        .unwrap();
    let send = |alice: &Client, sequence, motion| {
        let message = ClientMessage::OwnedPhysics {
            delivery: 0,
            sequence,
            bodies: vec![motion],
        };
        alice
            .link
            .send(
                &encode(&message).unwrap(),
                Delivery::Unreliable(Lane::GAMEPLAY),
            )
            .unwrap();
    };
    send(&alice, 1, old);
    let mut current = session.until(|_| grant(&mut alice, Some(old.epoch)));
    assert_eq!(current.transform.translation.0, [1.0, 5.0, 0.0]);
    current.transform.translation.0[0] = 2.0;
    send(&alice, 2, current);
    send(&alice, 3, old);
    alice
        .link
        .send(
            &encode(&ClientMessage::Ping(42)).unwrap(),
            Delivery::Unreliable(Lane::GAMEPLAY),
        )
        .unwrap();
    session.until(|_| {
        alice.drain();
        alice
            .heard
            .iter()
            .any(|m| matches!(m, ServerMessage::Pong(42)))
            .then_some(())
    });
    assert_eq!(
        session.answer(control.players()).unwrap()[0].position,
        Some([2.0, 5.0, 0.0])
    );
    session.finish();
}

#[test]
fn teleport_moves_controlled_object() {
    let mut session = Session::start("teleport", ServerOptions::default());
    let control = session.server.control();
    let alice = session.join("Alice");
    session.players_once(|players| players.iter().any(|player| player.controlled.is_some()));
    session
        .answer(control.teleport(alice.id, [10.0, 20.0, -30.0]))
        .unwrap();
    let players = session.answer(control.players()).unwrap();
    assert_eq!(players[0].position, Some([10.0, 20.0, -30.0]));
    assert_eq!(
        session.answer(control.teleport(alice.id, [f32::NAN, 0.0, 0.0])),
        Err(ControlError::Refused("the position must be finite".into()))
    );
    assert_eq!(
        session.answer(control.teleport(7, [0.0, 0.0, 0.0])),
        Err(ControlError::NoSuchPlayer(7))
    );
    session.finish();
}

#[derive(Default)]
struct Journal {
    events: Vec<String>,
    ticks: usize,
}

struct Doorman(Arc<Mutex<Journal>>);

impl ServerPlugin for Doorman {
    fn started(&mut self, _server: &mut PluginContext<'_>) {
        self.0.lock().unwrap().events.push("started".into());
    }

    fn admit(
        &mut self,
        attempt: &JoinAttempt,
        _server: &mut PluginContext<'_>,
    ) -> Result<(), Refusal> {
        if attempt.username == "Mallory" {
            return Err(Refusal::new("not_invited", "Mallory is not on the list"));
        }
        Ok(())
    }

    fn joined(&mut self, player: &PlayerEntry, server: &mut PluginContext<'_>) {
        server.message(
            Some(player.player_id),
            format!("Welcome, {}!", player.username),
        );
        let here = server.players().count();
        self.0
            .lock()
            .unwrap()
            .events
            .push(format!("joined {} ({here} here)", player.username));
    }

    fn left(&mut self, player: &PlayerEntry, reason: &str, _server: &mut PluginContext<'_>) {
        self.0
            .lock()
            .unwrap()
            .events
            .push(format!("left {} {reason}", player.username));
    }

    fn tick(&mut self, _server: &mut PluginContext<'_>) {
        self.0.lock().unwrap().ticks += 1;
    }
}

#[test]
fn plugin_kick_chain_is_bounded() {
    struct Chain;
    impl ServerPlugin for Chain {
        fn left(&mut self, _: &PlayerEntry, _: &str, server: &mut PluginContext<'_>) {
            if let Some(next) = server.players().next() {
                server.kick(next.player_id, "linked");
            }
        }
    }
    let mut session = Session::start(
        "kick-chain",
        ServerOptions {
            plugins: vec![Box::new(Chain)],
            max_players: 24,
            ..Default::default()
        },
    );
    let clients: Vec<_> = (0..24).map(|i| session.join(&format!("Bot{i}"))).collect();
    let control = session.server.control();
    session
        .answer(control.kick(clients[0].id, "start"))
        .unwrap();
    assert_eq!(session.server.player_count(), 7);
    session.finish();
}

#[test]
fn plugin_hooks_handle_admission_and_departure() {
    let journal = Arc::new(Mutex::new(Journal::default()));
    let mut session = Session::start(
        "plugins",
        ServerOptions {
            plugins: vec![Box::new(Doorman(Arc::clone(&journal)))],
            ..ServerOptions::default()
        },
    );
    let mut mallory = session.connect("Mallory");
    session.until(|_| mallory.error());
    assert_eq!(
        mallory.error(),
        Some((
            "not_invited".to_owned(),
            "Mallory is not on the list".to_owned()
        ))
    );
    assert_eq!(session.server.player_count(), 0);

    let mut alice = session.join("Alice");
    let mut bob = session.join("Bob");
    session.until(|_| (!alice.notices().is_empty()).then_some(()));
    assert_eq!(alice.notices(), ["Welcome, Alice!"]);

    let control = session.server.control();
    session.answer(control.kick(bob.id, "Goodbye")).unwrap();
    session.until(|_| bob.error());
    assert_eq!(
        bob.error(),
        Some(("kicked".to_owned(), "Goodbye".to_owned()))
    );

    session.until(|_| (journal.lock().unwrap().ticks > 0).then_some(()));
    let events = journal.lock().unwrap().events.clone();
    assert_eq!(
        events,
        [
            "started",
            "joined Alice (1 here)",
            "joined Bob (2 here)",
            "left Bob kicked"
        ]
    );
    session.finish();
}

#[test]
fn simulation_settings_update_atomically() {
    let mut session = Session::start("simulation", ServerOptions::default());
    let control = session.server.control();
    let mut settings = session.answer(control.info()).unwrap().simulation;
    assert!(settings.player_collisions);
    settings.player_collisions = false;
    settings.motion_rate = 45;
    session
        .answer(control.set_simulation_settings(settings))
        .unwrap();
    assert_eq!(session.answer(control.info()).unwrap().simulation, settings);
    let mut invalid = settings;
    invalid.motion_rate = 61;
    invalid.player_collisions = true;
    assert!(matches!(
        session.answer(control.set_simulation_settings(invalid)),
        Err(ControlError::Refused(_))
    ));
    assert_eq!(session.answer(control.info()).unwrap().simulation, settings);
    session.finish();
}

#[test]
fn astra_refusal_preserves_existing_session() {
    let journal = Arc::new(Mutex::new(Journal::default()));
    let mut session = Session::with_game(
        "join-filter",
        ServerOptions {
            join: verified_joins(),
            plugins: vec![Box::new(Doorman(Arc::clone(&journal)))],
            ..Default::default()
        },
        r#"
        local players = game:GetService("Players")
        players:SetJoinFilter(function(attempt)
            assert(attempt.Address == "loopback" and attempt.IPAddress == nil)
            if attempt.IsReconnect then
                assert(attempt.PlayerCount == 1 and attempt.MaxPlayers == 7)
                assert(players:GetPlayerByUserId(attempt.UserId) ~= nil)
                return false, "Already connected"
            end
            return true
        end)
        "#,
    );
    let mut alice = session.join("Alice");
    let control = session.server.control();
    session.answer(control.set_max_players(7)).unwrap();
    let mut retry = session.connect("Alice");
    assert_eq!(
        session.until(|_| retry.error()),
        ("join_refused".into(), "Already connected".into())
    );
    session
        .answer(control.message(Some(alice.id), "Still here"))
        .unwrap();
    session.until(|_| (alice.notices().len() == 2).then_some(()));
    assert_eq!(alice.notices(), ["Welcome, Alice!", "Still here"]);
    assert_eq!(session.server.metrics().json()["joins"], 1);
    assert_eq!(
        journal.lock().unwrap().events,
        ["started", "joined Alice (1 here)"]
    );
    session.finish();
}

#[test]
fn join_filter_errors_fail_closed() {
    let mut session = Session::with_game(
        "join-errors",
        ServerOptions::default(),
        r#"
        game.Players:SetJoinFilter(function(attempt)
            if attempt.Name == "Alice" then error("private detail") end
            if attempt.Name == "Bob" then return nil end
            return true
        end)
        "#,
    );
    for name in ["Alice", "Bob"] {
        let mut client = session.connect(name);
        assert_eq!(
            session.until(|_| client.error()),
            (
                "join_refused".into(),
                "This server declined the join".into()
            )
        );
        assert_eq!(session.server.player_count(), 0);
    }
    session.join("Eve");
    session.finish();
}

#[test]
fn open_join_rejects_duplicate_player_name() {
    let mut session = Session::start("impostor", ServerOptions::default());
    let mut alice = session.join("Alice");
    let before = session.server.players()[0].connection_id;
    for name in ["Alice", " Alice\n"] {
        let mut impostor = session.connect(name);
        assert_eq!(session.until(|_| impostor.error()).0, "name_in_use");
    }
    let control = session.server.control();
    session
        .answer(control.message(Some(alice.id), "Still here"))
        .unwrap();
    session.until(|_| (alice.notices() == ["Still here"]).then_some(()));
    assert_eq!(alice.error(), None);
    assert_eq!(session.server.players()[0].connection_id, before);

    alice.link.close();
    session.until(|server| (server.player_count() == 0).then_some(()));
    session.join("Alice");
    session.finish();
}

#[test]
fn pending_reconnect_keeps_free_slot() {
    let mut session = Session::start(
        "pending-rejoin",
        ServerOptions {
            join: verified_joins(),
            max_players: 2,
            ..Default::default()
        },
    );
    let mut original = session.join("Alice");
    let before = session.server.players()[0].connection_id;
    let replacement = session.connect("Alice");
    let mut bob = session.connect("Bob");
    let mut carol = session.connect("Carol");
    session.until(|server| {
        assert_eq!(bob.error(), None);
        (server.player_count() == 2).then_some(())
    });
    assert_eq!(session.until(|_| original.error()).0, "duplicate_login");
    assert_eq!(session.until(|_| carol.error()).0, "server_full");
    let alice = session
        .server
        .players()
        .into_iter()
        .find(|player| player.player_id == replacement.id)
        .unwrap();
    assert_ne!(alice.connection_id, before);
    session.finish();
}

#[test]
fn duplicate_login_ends_hover_before_removal() {
    use serde_json::json;
    let mut session = Session::with_game(
        "hover-rejoin",
        ServerOptions {
            join: verified_joins(),
            ..ServerOptions::default()
        },
        &format!(
            r#"{GAME}
            local button = Object.block({{ Parent = world }})
            button.Name = "Button"
            button:RemoveComponent(RigidBody)
            local click = button:AddComponent(Clickable)
            click.MaxActivationDistance = 1000
            local heard = {{}}
            click.HoverEnter:Connect(function() table.insert(heard, "enter") end)
            click.HoverLeave:Connect(function() table.insert(heard, "leave") end)
            game.Players.PlayerRemoving:Connect(function() table.insert(heard, "removing") end)
            game.Players:SetAdminCommand("heard", function() return heard end)
            "#
        ),
    );
    let control = session.server.control();
    let mut alice = session.join("Alice");
    let part_id = session.until(|_| {
        alice.drain();
        let mut records = alice.heard.iter().flat_map(crate::session::records_of);
        records.find(|(_, name)| name == "Button").map(|(id, _)| id)
    });
    alice
        .link
        .send(
            &encode(&ClientMessage::HoverPart {
                part_id: Some(part_id),
            })
            .unwrap(),
            Delivery::ReliableOrdered(Lane::GAMEPLAY),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let heard_once = |session: &mut Session, count: usize| loop {
        let heard = session.answer(control.command("heard", json!({}))).unwrap();
        if heard.as_array().is_some_and(|heard| heard.len() >= count) {
            return heard;
        }
        assert!(Instant::now() < deadline, "only {heard} came");
    };
    assert_eq!(heard_once(&mut session, 1), json!(["enter"]));
    let _replacement = session.connect("Alice");
    assert_eq!(
        heard_once(&mut session, 3),
        json!(["enter", "leave", "removing"])
    );
    session.finish();
}

#[test]
fn astra_commands_target_live_connections() {
    use serde_json::json;
    struct Operator;
    impl ServerPlugin for Operator {
        fn admin_command(
            &mut self,
            name: &str,
            _: &serde_json::Value,
            _: &mut PluginContext<'_>,
        ) -> Option<Result<serde_json::Value, String>> {
            (name == "priority").then_some(Ok(json!("operator")))
        }
    }
    let mut session = Session::with_game(
        "game-commands",
        ServerOptions {
            plugins: vec![Box::new(Operator)],
            ..Default::default()
        },
        r#"
        local players = game.Players
        players:SetAdminCommand("priority", function() return "game" end)
        players:SetAdminCommand("fail", function() error("private detail") end)
        players:SetAdminCommand("notify", function(args)
            local player = players:GetPlayerByUserId(args.id)
            if not player then return nil, "No such player" end
            assert(player:SendNotice(args.text))
            players:SetAdminCommand("notify", nil)
            return { connection = player:GetConnectionInfo().ConnectionId, data = args.data }
        end)
        "#,
    );
    let mut alice = session.join("Alice");
    let mut bob = session.join("Bob");
    let control = session.server.control();
    let id = session
        .answer(control.players())
        .unwrap()
        .into_iter()
        .find(|p| p.player_id == alice.id)
        .unwrap()
        .connection_id;
    assert_eq!(
        session.answer(control.command("priority", json!({}))),
        Ok(json!("operator"))
    );
    assert_eq!(
        session.answer(control.command("fail", json!({}))),
        Err(ControlError::Refused(
            "The game could not handle this command".into()
        ))
    );
    assert_eq!(
        session.answer(control.command("notify", json!({"id": -1}))),
        Err(ControlError::Refused("No such player".into()))
    );
    let args = json!({"id": alice.id, "text": " hello\tthere ", "data": [1, null, {}]});
    assert_eq!(
        session.answer(control.command("notify", args)),
        Ok(json!({"connection": id, "data": [1, null, {}]}))
    );
    assert_eq!(
        session.answer(control.command("notify", json!({}))),
        Err(ControlError::UnknownCommand("notify".into()))
    );
    session.until(|_| (!alice.notices().is_empty()).then_some(()));
    assert_eq!(alice.notices(), ["hellothere"]);
    assert!(bob.notices().is_empty());
    session.finish();
}

#[test]
fn sequenced_remote_delivers_latest_to_target() {
    let mut session = Session::with_game(
        "aim-update",
        ServerOptions::default(),
        r#"
        local remote = Instance.new("RemoteEvent", game:GetService("Shared"))
        remote.Name = "Aim"
        remote.DeliveryMode = "UnreliableSequenced"
        remote.Channel = 6
        remote.OnServerEvent:Connect(function(sender, aim)
            if sender.Name ~= "Alice" or typeof(aim) ~= "buffer" or buffer.len(aim) ~= 4 then return end
            local listener = game.Players.Bob
            remote:FireClient(listener, sender.Name, buffer.create(4))
            remote:FireClient(listener, sender.Name, aim)
            sender:SendNotice("sent")
        end)
        "#,
    );
    let mut alice = session.join("Alice");
    let mut bob = session.join("Bob");
    let mut eve = session.join("Eve");
    let (id, event_id, delivery) = session.until(|_| alice.remote("Aim"));
    assert_eq!(
        delivery,
        Delivery::UnreliableSequenced(Lane::new(6).unwrap())
    );
    let aim = RemoteValue::Buffer(vec![5, 8, 13, 21]);
    let packet = encode(&ClientMessage::RemoteEvent(RemoteInvocation {
        instance_id: id,
        event_id,
        call_id: 0,
        arguments: vec![aim.clone()],
    }))
    .unwrap();
    alice
        .link
        .send(
            &packet,
            Delivery::UnreliableSequenced(Lane::new(6).unwrap()),
        )
        .unwrap();
    session.until(|_| (!alice.notices().is_empty()).then_some(()));
    let received = bob.events(id);
    assert_eq!(received.len(), 1);
    assert_eq!(received[0], [RemoteValue::text("Alice"), aim]);
    assert!(alice.events(id).is_empty() && eve.events(id).is_empty());
    session.finish();
}

#[test]
fn quick_messages_validate_phrase_and_target() {
    let mut session = Session::with_game(
        "quick-messages",
        ServerOptions::default(),
        include_str!("../examples/quick_messages.server.astra"),
    );
    let mut alice = session.join("Alice");
    let mut bob = session.join("Bob");
    let mut eve = session.join("Eve");
    let (id, event_id, delivery) = session.until(|_| alice.remote("QuickMessage"));
    assert_eq!(delivery, Delivery::ReliableOrdered(Lane::GAMEPLAY));
    for phrase in ["unlisted", "Help"] {
        let args = [
            RemoteValue::Number(bob.id as f64),
            RemoteValue::text(phrase),
        ];
        let event = RemoteInvocation::event(id, event_id, &args).unwrap();
        let packet = encode(&ClientMessage::RemoteEvent(event)).unwrap();
        alice.link.send(&packet, delivery).unwrap();
    }
    session.until(|_| (!bob.events(id).is_empty()).then_some(()));
    assert_eq!(
        bob.events(id),
        [vec![
            RemoteValue::Number(alice.id as f64),
            RemoteValue::text("Help")
        ]]
    );
    assert!(alice.events(id).is_empty() && eve.events(id).is_empty());
    session.finish();
}

fn admitted_blob_folder(from: &str) -> Option<String> {
    use asterune_net_udp::Authorization;
    let request = asterune_game_protocol::ConnectRequest {
        protocol_version: asterune_game_protocol::PROTOCOL_VERSION,
        capabilities: asterune_game_protocol::ProtocolCapabilities::CURRENT,
        join_token: "ada".into(),
        join_payload: Default::default(),
        client_public_key: [0; asterune_game_protocol::HANDSHAKE_PUBLIC_KEY_BYTES],
        binding_session: None,
        binding_proof: None,
        local_blobs: Some("//elsewhere/share".into()),
        blob_cache: false,
    };
    let authority = asterune_server_core::udp_authority(asterune_server_core::JoinPolicy::Open);
    let answer = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(authority.authorize(request, from.parse().unwrap()));
    let Authorization::Accept(accepted) = answer else {
        panic!("an open server takes everyone");
    };
    asterune_game_protocol::decode::<JoinedPlayer>(&accepted.identity)
        .unwrap()
        .local_blobs
}

#[test]
fn blob_directory_requires_local_client() {
    assert_eq!(admitted_blob_folder("203.0.113.7:9000"), None);
    assert_eq!(admitted_blob_folder("192.168.1.20:9000"), None);
    for local in ["127.0.0.1:9000", "[::1]:9000", "[::ffff:127.0.0.1]:9000"] {
        assert_eq!(
            admitted_blob_folder(local).as_deref(),
            Some("//elsewhere/share"),
            "{local}"
        );
    }
}

fn socket_answer(tag: &str, untrusted: bool) -> String {
    let mut session = Session::with_game(
        tag,
        ServerOptions {
            untrusted,
            ..ServerOptions::default()
        },
        r#"
            game:GetService("Players").PlayerAdded:Connect(function(player)
                local ok, said = pcall(function()
                    return game:GetService("Sockets"):BindUdp(0)
                end)
                player:Kick(if ok then "opened" else tostring(said))
            end)
        "#,
    );
    let mut ada = session.connect("Ada");
    let (_, said) = session.until(|_| ada.error());
    session.finish();
    said
}

#[test]
fn untrusted_server_script_refused_sockets() {
    let refused = socket_answer("untrusted", true);
    assert!(
        refused.contains("not trusted on this computer"),
        "{refused}"
    );
    assert_eq!(socket_answer("trusted", false), "opened");
}

#[test]
fn exported_server_runs_compiled_script() {
    use asterune_game_core::instance::{ClassId, InstanceComponent, ScriptComponent};
    use asterune_game_core::scripting::compiled::{ShippingCompiler, encode};
    use asterune_game_core::serialize;
    let bytecode = ShippingCompiler::new(true)
        .unwrap()
        .compile(
            r#"
                game:GetService("Players").PlayerAdded:Connect(function(player)
                    player:Kick("compiled")
                end)
            "#,
        )
        .unwrap();
    let mut world = asterune_game_core::World::new();
    let server = world.data_model.get_service(ClassId::Server).unwrap();
    let arena = world.instances_mut();
    let script = arena.allocate(
        ClassId::Script,
        "Main",
        InstanceComponent::Script(ScriptComponent {
            source: encode(&bytecode),
            ..Default::default()
        }),
    );
    arena.set_parent(script, Some(server)).unwrap();
    let root = asterune_testkit::scratch("server-control-compiled");
    let place = root.join("place.astx");
    std::fs::write(&place, serialize::save_astx(arena).unwrap()).unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let server = Server::start(
        ServerOptions {
            place: PlaceSource {
                place_path: Some(place.display().to_string()),
                ..PlaceSource::default()
            },
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .unwrap();
    let mut session = Session {
        server,
        listener,
        root,
    };
    let mut ada = session.connect("Ada");
    let (_, said) = session.until(|_| ada.error());
    assert_eq!(said, "compiled");
    session.finish();
}
