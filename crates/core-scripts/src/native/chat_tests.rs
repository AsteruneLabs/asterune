use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::native::Role;
use asterune_game_core::world::World;
use asterune_game_core::world_api::{
    BindableEvent, BindableFunction, BubbleColor, Folder, NamedClass, RemoteEvent, RemoteValue,
    Vec3, WorldEdit, WorldRead,
};

use super::chat::{BURST, FILTER, FILTER_SECONDS, LINE, NOT_SENT, NOTICE, SAY, SCRIPT, TOO_FAST};
use super::shell::{RELAY_CHATTED, RELAY_FOLDER, RELAY_SUBMITTED, RELAY_SYSTEM, chat_relay};
use crate::test_support::{Bare, no_game};

type Filter = Box<dyn Fn(i64, &str) -> Result<Vec<RemoteValue>, String>>;

struct Peer {
    host: Bare,
    fired: u64,
    bubbled: u64,
    calls: u64,
    heard: Vec<(i64, String)>,
    system: Vec<String>,
    bubbles: Vec<(String, BubbleColor)>,
    filter: Option<Option<Filter>>,
}

impl Peer {
    fn new(context: RuntimeContext, role: Role, local: Option<i64>) -> Self {
        let world = WorldRef::new(World::new_with_context(context));
        world.borrow_mut().add_floor();
        {
            let mut world = world.borrow_mut();
            world.add_player_with_body(1, "Ann", Vec3::ZERO);
            world.add_player(2, "Bo");
            world.set_local_player_id(local);
            world.install_game(role, &[SCRIPT], no_game).unwrap();
        }
        Self::of(Bare(world, role))
    }

    fn of(host: Bare) -> Self {
        Self {
            host,
            fired: 0,
            bubbled: 0,
            calls: 0,
            heard: Vec::new(),
            system: Vec::new(),
            bubbles: Vec::new(),
            filter: None,
        }
    }

    fn set_filter(&mut self, filter: Option<Filter>) {
        let function = self.filter_function();
        self.host
            .0
            .borrow_mut()
            .set_bindable_handler(function, true);
        self.filter = Some(filter);
    }

    fn filter_function(&self) -> InstanceId {
        let world = self.host.0.borrow();
        let read = WorldRead::new(&world);
        let relay = chat_relay(&read).unwrap();
        read.find_first_child::<BindableFunction>(relay.folder, FILTER)
            .unwrap()
            .unwrap()
            .id()
    }

    fn frame(&mut self) {
        self.host.frame();
        self.answer_filter();
        let world = self.host.0.borrow();
        let read = WorldRead::new(&world);
        let (fired, cursor) = read.bindable_fires_since(self.fired);
        self.fired = cursor;
        if let Some(relay) = chat_relay(&read) {
            for fired in &fired {
                if fired.is(relay.chatted) {
                    let [RemoteValue::Instance(who), text] = &fired.arguments[..] else {
                        panic!(
                            "Chatted carries a player and a message: {:?}",
                            fired.arguments
                        );
                    };
                    let player = read
                        .players()
                        .into_iter()
                        .find(|id| read.player_instance(*id).unwrap().id() == *who)
                        .expect("Chatted names a player");
                    self.heard.push((player, text.as_str().unwrap().to_owned()));
                } else if relay.system.is_some_and(|system| fired.is(system)) {
                    self.system
                        .push(fired.arguments[0].as_str().unwrap().to_owned());
                }
            }
        }
        let (bubbles, cursor) = read.bubbles_since(self.bubbled);
        self.bubbled = cursor;
        self.bubbles.extend(
            bubbles
                .into_iter()
                .map(|bubble| (bubble.message, bubble.color)),
        );
    }

    fn answer_filter(&mut self) {
        let Some(filter) = &self.filter else {
            return;
        };
        let mut world = self.host.0.borrow_mut();
        let calls: Vec<_> = world
            .bindable_invocations()
            .since(self.calls)
            .cloned()
            .collect();
        self.calls = world.bindable_invocations().end();
        let Some(filter) = filter else {
            return;
        };
        for call in calls {
            let [RemoteValue::Instance(who), text] = &call.arguments[..] else {
                panic!(
                    "Filter is given a player and a message: {:?}",
                    call.arguments
                );
            };
            let read = WorldRead::new(&world);
            let player = read
                .players()
                .into_iter()
                .find(|id| read.player_instance(*id).unwrap().id() == *who)
                .expect("Filter is given a player");
            let answer = filter(player, text.as_str().unwrap());
            world.complete_invocation(call.call, answer);
        }
    }

    fn edit<T>(&self, change: impl FnOnce(&mut WorldEdit) -> T) -> T {
        let mut world = self.host.0.borrow_mut();
        change(&mut WorldEdit::new(&mut world))
    }

    fn submit(&self, text: &str) {
        self.edit(|scene| {
            let relay = chat_relay(&scene.read()).expect("the relay is here");
            scene
                .fire_bindable(relay.submitted, (text.to_owned(),))
                .unwrap();
        });
    }

    fn announce(&self, text: &str) {
        self.edit(|scene| {
            let relay = chat_relay(&scene.read()).expect("the relay is here");
            scene
                .fire_bindable(relay.system.expect("a System event"), (text.to_owned(),))
                .unwrap();
        });
    }

    fn say_remote(&self) -> asterune_game_core::world_api::Handle<RemoteEvent> {
        let world = self.host.0.borrow();
        let read = WorldRead::new(&world);
        let relay = chat_relay(&read).unwrap();
        read.find_first_child::<RemoteEvent>(relay.folder, SAY)
            .unwrap()
            .unwrap()
    }
}

fn server() -> Peer {
    let server = Peer::new(RuntimeContext::Server, Role::Server, None);
    server.host.0.borrow_mut().set_serving(true);
    server
}

fn client(player: i64) -> Peer {
    let client = Peer::new(RuntimeContext::Client, Role::Client, Some(player));
    client.host.0.borrow_mut().set_networked(true);
    client
}

fn replicate(client: &Peer) {
    client.edit(|scene| {
        let shared = scene.shared().unwrap();
        let folder = scene.spawn(Folder::named(RELAY_FOLDER), shared).unwrap();
        for name in [RELAY_SUBMITTED, RELAY_CHATTED, RELAY_SYSTEM] {
            scene.spawn(BindableEvent::named(name), folder).unwrap();
        }
        scene
            .spawn(BindableFunction::named(FILTER), folder)
            .unwrap();
        for name in [SAY, LINE, NOTICE] {
            scene.spawn(RemoteEvent::named(name), folder).unwrap();
        }
    });
}

fn remote_named(world: &World, name: &str) -> InstanceId {
    let read = WorldRead::new(world);
    let relay = chat_relay(&read).unwrap();
    read.find_first_child::<RemoteEvent>(relay.folder, name)
        .unwrap()
        .unwrap()
        .id()
}

fn remote_name(world: &World, id: InstanceId) -> String {
    world.instances().get(id).unwrap().name.clone()
}

fn pump(server: &Peer, clients: &[(i64, &Peer)]) {
    for (player, client) in clients {
        let sent = client.host.0.borrow_mut().drain_remote_messages();
        for message in sent {
            assert!(message.to_server);
            let name = remote_name(&client.host.0.borrow(), message.instance_id);
            let mut world = server.host.0.borrow_mut();
            let remote = remote_named(&world, &name);
            world.receive_remote_event(remote, Some(*player), message.arguments);
        }
    }
    let sent = server.host.0.borrow_mut().drain_remote_messages();
    for message in sent {
        let name = remote_name(&server.host.0.borrow(), message.instance_id);
        for (player, client) in clients {
            if message.player_id.is_none_or(|to| to == *player) {
                let mut world = client.host.0.borrow_mut();
                let remote = remote_named(&world, &name);
                world.receive_remote_event(remote, None, message.arguments.clone());
            }
        }
    }
}

fn round_trip(server: &mut Peer, ann: &mut Peer, bo: &mut Peer) {
    ann.frame();
    bo.frame();
    pump(server, &[(1, ann), (2, bo)]);
    server.frame();
    server.frame();
    pump(server, &[(1, ann), (2, bo)]);
    ann.frame();
    bo.frame();
}

fn connected() -> (Peer, Peer, Peer) {
    let mut server = server();
    server.frame();
    let mut ann = client(1);
    let mut bo = client(2);
    replicate(&ann);
    replicate(&bo);
    ann.frame();
    bo.frame();
    (server, ann, bo)
}

fn answer(said: Option<&str>, reason: Option<&str>) -> Result<Vec<RemoteValue>, String> {
    let value = |text: Option<&str>| text.map_or(RemoteValue::Nil, |text| text.into());
    Ok(vec![value(said), value(reason)])
}

#[test]
fn server_creates_chat_relay() {
    let mut server = server();
    server.frame();
    let world = server.host.0.borrow();
    let read = WorldRead::new(&world);
    let relay = chat_relay(&read).expect("Shared.Chat with Submitted and Chatted");
    assert!(relay.system.is_some());
    assert!(
        read.find_first_child::<BindableFunction>(relay.folder, FILTER)
            .unwrap()
            .is_some()
    );
    for name in [SAY, LINE, NOTICE] {
        assert!(
            read.find_first_child::<RemoteEvent>(relay.folder, name)
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn chat_relay_broadcasts_to_all_clients() {
    let (mut server, mut ann, mut bo) = connected();
    ann.submit("hello");
    ann.frame();
    pump(&server, &[(1, &ann), (2, &bo)]);
    server.frame();
    pump(&server, &[(1, &ann), (2, &bo)]);
    ann.frame();
    bo.frame();
    let said = vec![(1, "hello".to_owned())];
    assert_eq!(
        server.heard, said,
        "with no filter, in the frame it arrives"
    );
    assert_eq!(ann.heard, said);
    assert_eq!(bo.heard, said);
}

#[test]
fn chat_bubbles_identify_player() {
    let (mut server, mut ann, mut bo) = connected();
    ann.submit("hello");
    bo.submit("bodiless");
    round_trip(&mut server, &mut ann, &mut bo);
    let bubble = vec![("hello".to_owned(), BubbleColor::White)];
    assert_eq!(ann.bubbles, bubble, "Bo has no body to bubble over");
    assert_eq!(bo.bubbles, bubble);
    assert!(server.bubbles.is_empty(), "a server has no screen");
}

#[test]
fn relay_cleans_lines() {
    let (mut server, mut ann, mut bo) = connected();
    let say = ann.say_remote();
    let long = "x".repeat(300);
    ann.edit(|scene| {
        scene
            .fire_server(say, ("  hi\u{7}there  ".to_owned(),))
            .unwrap();
        scene.fire_server(say, ("   ".to_owned(),)).unwrap();
        scene.fire_server(say, (long,)).unwrap();
        scene.fire_server(say, (7.0,)).unwrap();
    });
    round_trip(&mut server, &mut ann, &mut bo);
    assert_eq!(bo.heard, [(1, "hithere".to_owned()), (1, "x".repeat(200))]);
}

#[test]
fn relay_notifies_rate_limited_player() {
    let (mut server, mut ann, mut bo) = connected();
    for n in 0..8 {
        ann.submit(&format!("a{n}"));
    }
    bo.submit("b");
    round_trip(&mut server, &mut ann, &mut bo);
    let from = |player| bo.heard.iter().filter(|(who, _)| *who == player).count();
    assert_eq!(from(1), BURST as usize);
    assert_eq!(from(2), 1, "another player's budget is their own");
    assert_eq!(bo.heard[0], (1, "a0".to_owned()));
    assert_eq!(ann.system, [TOO_FAST; 3]);
    assert!(bo.system.is_empty());
}

#[test]
fn filter_rewrites_and_drops_lines() {
    let (mut server, mut ann, mut bo) = connected();
    server.set_filter(Some(Box::new(|player, text| match (player, text) {
        (1, "darn it") => answer(Some("**** it"), None),
        (1, "buy coins") => answer(None, Some("  No ads, please. ")),
        (1, "broken") => Err("attempt to index nil".to_owned()),
        (2, "shh") => answer(None, None),
        (2, "blank") => answer(Some(" \u{7} "), Some("Say something.")),
        _ => answer(Some(text), None),
    })));
    for line in ["darn it", "buy coins", "broken", "fine"] {
        ann.submit(line);
    }
    bo.submit("shh");
    bo.submit("blank");
    round_trip(&mut server, &mut ann, &mut bo);
    let kept = vec![(1, "**** it".to_owned()), (1, "fine".to_owned())];
    assert_eq!(server.heard, kept);
    assert_eq!(bo.heard, kept);
    assert_eq!(ann.system, ["No ads, please.", NOT_SENT]);
    assert_eq!(bo.system, ["Say something."], "only the speaker is told");
}

#[test]
fn filter_timeout_drops_message() {
    let (mut server, mut ann, mut bo) = connected();
    server.set_filter(None);
    ann.submit("anyone?");
    round_trip(&mut server, &mut ann, &mut bo);
    assert!(bo.heard.is_empty());
    let frames = (FILTER_SECONDS * 60.0) as usize + 2;
    for _ in 0..frames {
        server.frame();
    }
    pump(&server, &[(1, &ann), (2, &bo)]);
    ann.frame();
    bo.frame();
    assert!(bo.heard.is_empty());
    assert_eq!(ann.system, [NOT_SENT]);
}

#[test]
fn server_system_lines_reach_every_client() {
    let (mut server, mut ann, mut bo) = connected();
    server.announce("  Round over!  ");
    server.announce("   ");
    round_trip(&mut server, &mut ann, &mut bo);
    assert_eq!(ann.system, ["Round over!"]);
    assert_eq!(bo.system, ["Round over!"]);
}

#[test]
fn client_sends_after_relay_connects() {
    let mut ann = client(1);
    ann.frame();
    assert!(ann.host.0.borrow_mut().drain_remote_messages().is_empty());
    replicate(&ann);
    ann.frame();
    ann.submit("now");
    ann.frame();
    let sent = ann.host.0.borrow_mut().drain_remote_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(remote_name(&ann.host.0.borrow(), sent[0].instance_id), SAY);
    assert_eq!(sent[0].arguments[0].as_str(), Some("now"));
    assert!(ann.heard.is_empty(), "heard once the server sends it back");
}

#[test]
fn offline_chat_displays_local_messages() {
    let mut solo = Peer::new(RuntimeContext::Client, Role::Solo, Some(1));
    solo.frame();
    solo.submit("  alone\u{7} ");
    solo.frame();
    assert_eq!(solo.heard, [(1, "alone".to_owned())]);
    assert_eq!(solo.bubbles, [("alone".to_owned(), BubbleColor::White)]);
    assert!(solo.host.0.borrow_mut().drain_remote_messages().is_empty());
    assert!(solo.host.0.borrow_mut().take_chat_requests().is_empty());
}

#[test]
fn offline_filter_notifies_local_player() {
    let mut solo = Peer::new(RuntimeContext::Client, Role::Solo, Some(1));
    solo.frame();
    solo.set_filter(Some(Box::new(|_, text| match text {
        "rude" => answer(None, Some("Be nice.")),
        _ => answer(Some(&text.to_uppercase()), None),
    })));
    solo.submit("rude");
    solo.submit("hi");
    solo.frame();
    solo.frame();
    assert_eq!(solo.heard, [(1, "HI".to_owned())]);
    assert_eq!(solo.system, ["Be nice."]);
    assert!(solo.host.0.borrow_mut().drain_remote_messages().is_empty());
}

#[cfg(feature = "astra")]
#[test]
fn astra_chat_relay_matches_native() {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::reflection::Variant;
    use asterune_game_core::scripting::ScriptHost;
    use asterune_game_core::session::{NetworkMode, NetworkRuntimeStats};

    use crate::test_support::no_errors;

    let world = |context| {
        let world = WorldRef::new(World::new_with_context(context));
        world.borrow_mut().add_floor();
        world.borrow_mut().add_player(1, "Ann");
        world.borrow_mut().add_player(2, "Bo");
        world
    };
    let server_world = world(RuntimeContext::Server);
    server_world.borrow_mut().set_serving(true);
    let server = ScriptHost::new(server_world.clone(), "Server.Chat").unwrap();
    server.set_network_stats(NetworkRuntimeStats {
        mode: NetworkMode::DedicatedServer,
        ..Default::default()
    });
    server.run(super::chat::ASTRA_TWIN, "Server.Chat").unwrap();
    server.step(1.0 / 60.0);
    no_errors(&server);
    assert!(chat_relay(&WorldRead::new(&server_world.borrow())).is_some());

    let client_world = world(RuntimeContext::Client);
    client_world.borrow_mut().set_local_player_id(Some(2));
    client_world.borrow_mut().set_networked(true);
    let client_peer = Peer::of(Bare(client_world.clone(), Role::Client));
    replicate(&client_peer);
    let client = ScriptHost::new_client(client_world.clone(), "Client.Chat").unwrap();
    client.set_local_player_id(2);
    client.set_network_stats(NetworkRuntimeStats {
        mode: NetworkMode::Client,
        ..Default::default()
    });
    client
        .run(
            r#"
            local Players = game:GetService("Players")
            local chat = game:GetService("Shared"):WaitForChild("Chat")
            chat:WaitForChild("Chatted").Event:Connect(function(player, message)
                Players:SetAttribute("Heard", player.Name .. ": " .. message)
            end)
            "#,
            "Listener",
        )
        .unwrap();
    client
        .run(super::chat::ASTRA_TWIN_CLIENT, "Client.Chat")
        .unwrap();
    client.step(1.0 / 60.0);
    no_errors(&client);

    client_peer.submit("from bo");
    client.step(1.0 / 60.0);
    no_errors(&client);
    let sent = client.drain_remote_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        remote_name(&client_world.borrow(), sent[0].instance_id),
        SAY
    );
    assert_eq!(sent[0].arguments[0].as_str(), Some("from bo"));

    let say = remote_named(&server_world.borrow(), SAY);
    server
        .fire_remote_event(say, 1, &["  hello\u{7}  ".into()])
        .unwrap();
    no_errors(&server);
    {
        let world = server_world.borrow();
        let read = WorldRead::new(&world);
        let relay = chat_relay(&read).unwrap();
        let ann = read.player_instance(1).unwrap().id();
        let (fired, _) = read.bindable_fires_since(0);
        let chatted: Vec<_> = fired
            .iter()
            .filter(|fired| fired.is(relay.chatted))
            .collect();
        assert_eq!(chatted.len(), 1);
        assert_eq!(chatted[0].arguments[0], RemoteValue::Instance(ann));
        assert_eq!(chatted[0].arguments[1].as_str(), Some("hello"));
    }
    let lines = server.drain_remote_messages();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].player_id, None, "to every client");
    assert_eq!(lines[0].arguments[0], RemoteValue::Number(1.0));
    assert_eq!(lines[0].arguments[1].as_str(), Some("hello"));

    let line = remote_named(&client_world.borrow(), LINE);
    client
        .fire_remote_client_event(line, &lines[0].arguments)
        .unwrap();
    no_errors(&client);
    let world = client_world.borrow();
    let players = world.data_model.get_service(ClassId::Players).unwrap();
    assert_eq!(
        world.instances().attribute(players, "Heard"),
        Some(&Variant::String("Ann: hello".into()))
    );
}

#[cfg(feature = "astra")]
#[test]
fn astra_chat_filter_notifies_sender() {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::reflection::Variant;
    use asterune_game_core::scripting::ScriptHost;
    use asterune_game_core::session::{NetworkMode, NetworkRuntimeStats};

    use crate::test_support::no_errors;

    let server_world = WorldRef::new(World::new_with_context(RuntimeContext::Server));
    server_world.borrow_mut().add_player(1, "Ann");
    server_world.borrow_mut().set_serving(true);
    let server = ScriptHost::new(server_world.clone(), "Server.Chat").unwrap();
    server.set_network_stats(NetworkRuntimeStats {
        mode: NetworkMode::DedicatedServer,
        ..Default::default()
    });
    server.run(super::chat::ASTRA_TWIN, "Server.Chat").unwrap();
    server
        .run(
            r#"
            local chat = game:GetService("Shared").Chat
            chat.Filter.OnInvoke = function(player, message)
                if message == "buy coins" then
                    return nil, "No ads, please."
                end
                return (string.gsub(message, "darn", "****"))
            end
            "#,
            "Game.Filter",
        )
        .unwrap();
    server.step(1.0 / 60.0);
    no_errors(&server);

    let say = remote_named(&server_world.borrow(), SAY);
    for line in ["darn it", "buy coins"] {
        server.fire_remote_event(say, 1, &[line.into()]).unwrap();
    }
    for _ in 0..(BURST as usize) {
        server.fire_remote_event(say, 1, &["more".into()]).unwrap();
    }
    server
        .run(
            r#"game:GetService("Shared").Chat.System:Fire("Round over!")"#,
            "Game.Announce",
        )
        .unwrap();
    no_errors(&server);
    let sent = server.drain_remote_messages();
    let name = |id| remote_name(&server_world.borrow(), id);
    let lines: Vec<_> = sent
        .iter()
        .filter(|message| name(message.instance_id) == LINE)
        .map(|message| message.arguments[1].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(lines, ["**** it", "more", "more", "more"]);
    let notices: Vec<_> = sent
        .iter()
        .filter(|message| name(message.instance_id) == NOTICE)
        .map(|message| {
            (
                message.player_id,
                message.arguments[0].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        notices,
        [
            (Some(1), "No ads, please.".to_owned()),
            (Some(1), TOO_FAST.to_owned()),
            (Some(1), TOO_FAST.to_owned()),
            (None, "Round over!".to_owned()),
        ]
    );

    let client_world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    client_world.borrow_mut().add_player(1, "Ann");
    client_world.borrow_mut().set_local_player_id(Some(1));
    client_world.borrow_mut().set_networked(true);
    replicate(&Peer::of(Bare(client_world.clone(), Role::Client)));
    let client = ScriptHost::new_client(client_world.clone(), "Client.Chat").unwrap();
    client.set_local_player_id(1);
    client.set_network_stats(NetworkRuntimeStats {
        mode: NetworkMode::Client,
        ..Default::default()
    });
    client
        .run(
            r#"
            game:GetService("Shared").Chat.System.Event:Connect(function(message)
                game:GetService("Players"):SetAttribute("Told", message)
            end)
            "#,
            "Listener",
        )
        .unwrap();
    client
        .run(super::chat::ASTRA_TWIN_CLIENT, "Client.Chat")
        .unwrap();
    client.step(1.0 / 60.0);
    let notice = remote_named(&client_world.borrow(), NOTICE);
    client
        .fire_remote_client_event(notice, &["Round over!".into()])
        .unwrap();
    no_errors(&client);
    let world = client_world.borrow();
    let players = world.data_model.get_service(ClassId::Players).unwrap();
    assert_eq!(
        world.instances().attribute(players, "Told"),
        Some(&Variant::String("Round over!".into()))
    );
}
