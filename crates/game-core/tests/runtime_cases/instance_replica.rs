use asterune_game_protocol::{InstanceUpdate, PlayerId};

use crate::World;
use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::game;
use crate::instance::{ClassId, InstanceId};
use crate::scripting::ScriptHost;
use crate::serialize::{instance_ids, load_astx_numbered, save_astx};
use crate::world::instance_replica::InstancePublisher;
use crate::world::replica::{ReplicaMirror, ReplicaPublisher};

const PLACE: &str = r#"
local holder = Object.block()
holder.Name = "Holder"
holder:RemoveComponent(RigidBody)
holder.Parent = world
local other = Object.block()
other.Name = "Other"
other:RemoveComponent(RigidBody)
other.Parent = world
local attachment = Instance.new("Object")
attachment.Name = "Grip"
attachment.Parent = holder
local sound = Instance.new("Sound")
sound.Name = "Hum"
sound.Volume = 0.25
sound.Parent = holder
local npc = Instance.new("Object")
npc.Name = "Crate"
npc.Parent = world
npc:AddComponent(Trigger)
local folder = Instance.new("Folder")
folder.Name = "Shared"
folder.Parent = game:GetService("Shared")
local motd = Instance.new("Folder")
motd.Name = "Motd"
motd:SetAttribute("Text", "hello")
motd.Parent = folder
local secret = Instance.new("Folder")
secret.Name = "Secret"
secret.Parent = game:GetService("Server")
"#;

struct Server {
    world: WorldRef,
    host: ScriptHost,
    publisher: InstancePublisher,
    replicas: ReplicaPublisher,
    place: (Vec<u8>, Vec<InstanceId>),
}

impl Server {
    fn new() -> Self {
        Self::with_place(PLACE)
    }

    fn with_place(source: &str) -> Self {
        let author = WorldRef::new(World::new());
        let host = ScriptHost::new(author.clone(), "Author").unwrap();
        host.run(source, "place").unwrap();
        let (bytes, ids) = {
            let world = author.borrow();
            let arena = world.instances();
            (save_astx(arena).unwrap(), instance_ids(arena))
        };
        let place = game::client_place_of(load_astx_numbered(&bytes, &ids).unwrap()).unwrap();
        let world = WorldRef::new(
            World::from_instance_arena(
                RuntimeContext::Server,
                load_astx_numbered(&bytes, &ids).unwrap(),
            )
            .unwrap(),
        );
        let host = ScriptHost::new(world.clone(), "Server").unwrap();
        let mut publisher = InstancePublisher::new();
        publisher.set_content(&place.0, &place.1);
        let mut replicas = ReplicaPublisher::new();
        replicas.set_content(&place.1);
        Self {
            world,
            host,
            publisher,
            replicas,
            place,
        }
    }

    fn run(&self, source: &str) {
        self.host.run(source, "change").unwrap();
    }

    fn pass(&mut self, clients: &mut [&mut Client]) -> Vec<Vec<InstanceUpdate>> {
        let players: Vec<PlayerId> = clients.iter().map(|client| client.player).collect();
        for client in clients.iter_mut() {
            if !client.joined {
                client.joined = true;
                let update = self.replicas.join(&self.world.borrow(), client.player);
                client
                    .mirror
                    .apply(&mut client.world.borrow_mut(), client.player, update);
            }
        }
        let output = self.replicas.pass(&mut self.world.borrow_mut());
        for client in clients.iter_mut() {
            client.mirror.apply(
                &mut client.world.borrow_mut(),
                client.player,
                output.for_player(client.player),
            );
        }
        let out = self.publisher.pass(&self.world.borrow(), &players);
        let mut sent = Vec::new();
        for client in clients.iter_mut() {
            let mut updates = Vec::new();
            for (player, batches) in &out {
                if *player != client.player {
                    continue;
                }
                for batch in batches {
                    updates.extend(batch.updates.iter().cloned());
                    let problems = client.world.borrow_mut().apply_instance_updates(
                        batch.updates.clone(),
                        &batch.records,
                        &batch.bytes,
                    );
                    assert!(problems.is_empty(), "{problems:?}");
                }
            }
            client
                .world
                .borrow()
                .instances()
                .check_invariants()
                .unwrap();
            client.host.step(1.0 / 60.0);
            sent.push(updates);
        }
        sent
    }
}

struct Client {
    player: PlayerId,
    world: WorldRef,
    host: ScriptHost,
    mirror: ReplicaMirror,
    joined: bool,
}

impl Client {
    fn new(server: &Server, player: PlayerId) -> Self {
        let (bytes, ids) = &server.place;
        let mut arena = load_astx_numbered(bytes, ids).unwrap();
        arena.use_client_ids();
        let world =
            WorldRef::new(World::from_instance_arena(RuntimeContext::Client, arena).unwrap());
        world.borrow_mut().set_networked(true);
        let host = ScriptHost::new(world.clone(), "Client").unwrap();
        Self {
            player,
            world,
            host,
            mirror: ReplicaMirror::new(),
            joined: false,
        }
    }

    fn eval(&self, expression: &str) -> String {
        self.host
            .run(
                &format!("print(\"EVAL \" .. tostring({expression}))"),
                "eval",
            )
            .unwrap();
        let logs = self.host.drain_logs();
        logs.iter()
            .rev()
            .find_map(|log| log.message.strip_prefix("EVAL ").map(str::to_owned))
            .unwrap_or_else(|| panic!("{expression} printed nothing: {logs:?}"))
    }
}

fn creates(updates: &[InstanceUpdate]) -> usize {
    updates
        .iter()
        .filter(|update| matches!(update, InstanceUpdate::Create { .. }))
        .count()
}

#[test]
fn joining_client_receives_world_once() {
    let mut server = Server::new();
    let mut client = Client::new(&server, 1);
    assert_eq!(client.eval("world:FindFirstChild('Holder')"), "nil");
    let sent = server.pass(&mut [&mut client]);
    assert_eq!(creates(&sent[0]), 5, "{:?}", sent[0]);
    assert_eq!(client.eval("world.Holder.Grip.ClassName"), "Object");
    assert_eq!(client.eval("world.Holder.Hum.Volume"), "0.25");
    assert_eq!(
        client.eval("world.Crate:GetComponent(Trigger).Below"),
        "false"
    );
    assert_eq!(
        client.eval("game.Shared.Shared.Motd:GetAttribute('Text')"),
        "hello"
    );
    assert_eq!(client.eval("game:FindFirstChild('Secret', true)"), "nil");

    for _ in 0..10 {
        server.host.step_simulation(1.0 / 60.0);
        let sent = server.pass(&mut [&mut client]);
        assert!(sent[0].is_empty(), "an idle server sent {:?}", sent[0]);
    }
}

#[test]
fn script_changes_reach_clients_property_by_property() {
    let mut server = Server::new();
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    client
        .host
        .run(
            r#"
            _G.heard = {}
            game.Shared.Shared.Motd:GetAttributeChangedSignal("Text"):Connect(function()
                table.insert(_G.heard, game.Shared.Shared.Motd:GetAttribute('Text'))
            end)
            "#,
            "listen",
        )
        .unwrap();

    server.run(
        r#"
        local shared = game.Shared.Shared
        shared.Motd:SetAttribute("Text", "welcome")
        world.Crate:GetComponent(Trigger).Below = true
        world.Holder.Hum.Name = "Drone"
        local made = Instance.new("Folder")
        made.Name = "Round"
        made:SetAttribute("Number", 3)
        made:AddTag("Live")
        local score = Instance.new("Folder")
        score.Name = "Score"
        score:SetAttribute("Value", 7)
        score.Parent = made
        made.Parent = shared
        world.Holder.Grip.Parent = world.Other
        "#,
    );
    let sent = server.pass(&mut [&mut client]);
    let changed: Vec<&InstanceUpdate> = sent[0]
        .iter()
        .filter(|update| matches!(update, InstanceUpdate::Change { .. }))
        .collect();
    assert!(
        changed.iter().any(|update| matches!(update,
            InstanceUpdate::Change { properties, .. } if properties == &["Trigger.Below".to_owned()])),
        "only the property that changed travels: {changed:?}"
    );
    assert_eq!(
        client.eval("game.Shared.Shared.Motd:GetAttribute('Text')"),
        "welcome"
    );
    assert_eq!(client.eval("_G.heard[1]"), "welcome");
    assert_eq!(
        client.eval("world.Crate:GetComponent(Trigger).Below"),
        "true"
    );
    assert_eq!(
        client.eval("world.Holder:FindFirstChild('Drone') ~= nil"),
        "true"
    );
    assert_eq!(
        client.eval("game.Shared.Shared.Round.Score:GetAttribute('Value')"),
        "7"
    );
    assert_eq!(
        client.eval("game.Shared.Shared.Round:GetAttribute('Number')"),
        "3"
    );
    assert_eq!(
        client.eval("game.Shared.Shared.Round:HasTag('Live')"),
        "true"
    );
    assert_eq!(
        client.eval("world.Other:FindFirstChild('Grip') ~= nil"),
        "true"
    );

    server.run(
        r#"
        game.Shared.Shared.Round:SetAttribute("Number", 4)
        game.Shared.Shared.Round.Score:Destroy()
        game.Shared.Shared.Motd.Parent = game:GetService("Server")
        "#,
    );
    server.pass(&mut [&mut client]);
    assert_eq!(
        client.eval("game.Shared.Shared.Round:GetAttribute('Number')"),
        "4"
    );
    assert_eq!(
        client.eval("game.Shared.Shared.Round:FindFirstChild('Score')"),
        "nil"
    );
    assert_eq!(
        client.eval("game.Shared.Shared:FindFirstChild('Motd')"),
        "nil"
    );
}

#[test]
fn client_and_server_share_flat_scene_layout() {
    let mut server = Server::with_place(
        r#"
        local level = Instance.new("Folder")
        level.Name = "level"
        level:SetAttribute("Night", true)
        level.Parent = world
        local floor = Object.block()
        floor.Name = "Floor"
        floor:RemoveComponent(RigidBody)
        floor.Parent = level
        "#,
    );
    server.world.borrow_mut().adopt_main_scene("level").unwrap();
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    assert_eq!(client.eval("world:FindFirstChild('level')"), "nil");
    assert_eq!(client.eval("world.Floor.ClassName"), "Object");
    assert_eq!(client.eval("world:GetAttribute('Night')"), "true");
}

#[test]
fn late_joiner_receives_world_updates() {
    let mut server = Server::new();
    let mut early = Client::new(&server, 1);
    server.pass(&mut [&mut early]);
    server.run(
        r#"
        game.Shared.Shared.Motd:SetAttribute("Text", "changed")
        game.Shared.Shared.Motd.Name = "Notice"
        game.Shared:SetAttribute("Open", true)
        world.Holder.Hum:Destroy()
        "#,
    );
    server.pass(&mut [&mut early]);
    let mut late = Client::new(&server, 2);
    server.pass(&mut [&mut early, &mut late]);
    for client in [&early, &late] {
        assert_eq!(
            client.eval("game.Shared.Shared.Notice:GetAttribute('Text')"),
            "changed"
        );
        assert_eq!(client.eval("game.Shared:GetAttribute('Open')"), "true");
        assert_eq!(client.eval("world.Holder:FindFirstChild('Hum')"), "nil");
        assert_eq!(client.eval("world.Holder.Grip.ClassName"), "Object");
    }
}

fn server_with_groups() -> Server {
    let server = Server::new();
    let (layers, problems) = crate::project_settings::SettingsLayers::from_project_json(
        r#"{ "Physics": { "CollisionGroups": ["Ghosts", "Walls"], "Apart": ["Ghosts:Walls"] } }"#,
    );
    assert!(problems.is_empty(), "{problems:?}");
    server.world.borrow_mut().set_settings_layers(layers);
    server
}

impl Client {
    fn collide(&self, a: &str, b: &str) -> bool {
        self.eval(&format!(
            "game:GetService('Physics'):CollisionGroupsAreCollidable('{a}', '{b}')"
        )) == "true"
    }

    fn groups(&self) -> String {
        self.eval(
            "(function() local names = {} \
             for _, group in game:GetService('Physics'):GetRegisteredCollisionGroups() do \
                 table.insert(names, group.name) end \
             return table.concat(names, ' ', 2) end)()",
        )
    }
}

#[test]
fn settings_collision_groups_reach_clients() {
    let mut server = server_with_groups();
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    assert!(!client.collide("Ghosts", "Walls"));
    assert!(client.collide("Ghosts", "Default"));
}

#[test]
fn scripted_collision_groups_reach_clients() {
    let mut server = Server::new();
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    server.run(
        "local Physics = game:GetService('Physics') \
         Physics:RegisterCollisionGroup('Cars') Physics:RegisterCollisionGroup('Boats') \
         Physics:CollisionGroupSetCollidable('Cars', 'Boats', false)",
    );
    server.pass(&mut [&mut client]);
    assert_eq!(client.groups(), "Cars Boats");
    assert!(!client.collide("Cars", "Boats"));

    server.run("game:GetService('Physics'):CollisionGroupSetCollidable('Cars', 'Boats', true)");
    server.pass(&mut [&mut client]);
    assert!(client.collide("Cars", "Boats"), "a later rule arrives too");

    server.run("game:GetService('Physics'):UnregisterCollisionGroup('Cars')");
    let mut late = Client::new(&server, 2);
    server.pass(&mut [&mut client, &mut late]);
    assert_eq!(client.groups(), "Boats");
    assert_eq!(late.groups(), "Boats");

    server.run("game:GetService('Physics'):UnregisterCollisionGroup('Boats')");
    server.pass(&mut [&mut client, &mut late]);
    assert_eq!(client.groups(), "");
}

#[test]
fn server_collision_rules_override_settings_on_clients() {
    let mut server = server_with_groups();
    server.run(
        "local Physics = game:GetService('Physics') \
         Physics:CollisionGroupSetCollidable('Ghosts', 'Walls', true) \
         Physics:CollisionGroupSetCollidable('Ghosts', 'Default', false)",
    );
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    client.host.step(1.0 / 60.0);
    assert!(client.collide("Ghosts", "Walls"));
    assert!(!client.collide("Ghosts", "Default"));
}

#[test]
fn client_collision_groups_survive_server_updates() {
    let mut server = server_with_groups();
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    client
        .host
        .run(
            "local Physics = game:GetService('Physics') \
             Physics:RegisterCollisionGroup('Sparks') \
             Physics:CollisionGroupSetCollidable('Sparks', 'Walls', false)",
            "effects",
        )
        .unwrap();
    server.run("game:GetService('Physics'):UnregisterCollisionGroup('Ghosts')");
    server.pass(&mut [&mut client]);
    assert_eq!(client.groups(), "Walls Sparks");
    assert!(!client.collide("Sparks", "Walls"));
    assert!(client.collide("Sparks", "Default"));
}

#[test]
fn service_settings_travel() {
    let mut server = Server::new();
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    server.run("game:GetService('Settings').Audio.DopplerScale = 3");
    let sent = server.pass(&mut [&mut client]);
    assert_eq!(
        client.eval("game:GetService('Settings').Audio.DopplerScale"),
        "3",
        "{sent:?}"
    );
}

fn shared(server: &Server) -> InstanceId {
    let world = server.world.borrow();
    let storage = world.data_model.get_service(ClassId::Shared).unwrap();
    world
        .instances()
        .find_first_child(storage, "Shared", false)
        .unwrap()
}

#[test]
fn audience_filters_private_instances() {
    let mut server = Server::new();
    let mut alice = Client::new(&server, 1);
    let mut bob = Client::new(&server, 2);
    server.pass(&mut [&mut alice, &mut bob]);
    let shared = shared(&server);
    server
        .world
        .borrow_mut()
        .set_replication_audience(shared, Some([1].into_iter().collect()));
    server.run("game.Shared.Shared.Motd:SetAttribute('Text', 'for alice')");
    server.pass(&mut [&mut alice, &mut bob]);
    assert_eq!(
        alice.eval("game.Shared.Shared.Motd:GetAttribute('Text')"),
        "for alice"
    );
    assert_eq!(bob.eval("game.Shared:FindFirstChild('Shared')"), "nil");

    server
        .world
        .borrow_mut()
        .set_replication_audience(shared, None);
    server.pass(&mut [&mut alice, &mut bob]);
    assert_eq!(
        bob.eval("game.Shared.Shared.Motd:GetAttribute('Text')"),
        "for alice"
    );
}

#[test]
fn mesh_part_includes_mesh() {
    let mut server = Server::new();
    server.run(
        r#"
        local mesh = Object.block()
        mesh.Name = "Blob"
        mesh:RemoveComponent(RigidBody)
        mesh:GetComponent(Geometry):MakeEditable()
        mesh.Parent = world
        "#,
    );
    let mut client = Client::new(&server, 1);
    let joined = server.pass(&mut [&mut client]);
    assert!(
        !joined[0]
            .iter()
            .any(|update| matches!(update, InstanceUpdate::Parent { parent: None, .. })),
        "a joiner keeps what the place gave it: {joined:?}"
    );
    server.run(
        r#"
        world.Blob:GetComponent(Geometry):MakeEditable()
        world.Blob:GetComponent(Renderable).TextureId = "astasset://blob.png"
        "#,
    );
    let sent = server.pass(&mut [&mut client]);
    assert_eq!(
        client.eval("world.Blob:GetComponent(Renderable).TextureId"),
        "astasset://blob.png",
        "{sent:?}"
    );
    assert_eq!(
        client.eval("world.Blob:GetComponent(Geometry).FaceCount"),
        "6",
        "the mesh came too"
    );
}

#[test]
fn references_outlive_delivery_message() {
    let mut server = Server::new();
    server.run(
        r#"
        local weld = Instance.new("Weld")
        weld.Object0 = world.Holder
        weld.Object1 = world.Other
        weld.Parent = world.Other
        world.Other:SetAttribute("Link", world.Holder.Grip)
        "#,
    );
    let mut client = Client::new(&server, 1);
    server.pass(&mut [&mut client]);
    assert_eq!(client.eval("world.Other.Weld.Object0"), "Holder");
    assert_eq!(client.eval("world.Other.Weld.Object1"), "Other");
    assert_eq!(client.eval("world.Other:GetAttribute('Link')"), "Grip");
}

#[test]
fn template_body_outside_world_moves_on_clients() {
    let mut server = Server::new();
    let mut client = Client::new(&server, 1);
    server.run(
        r#"local template = Object.block()
template.Name = "Template"
template.Position = Vector3.new(1, 0, 0)
template.Parent = game:GetService("Shared")"#,
    );
    server.pass(&mut [&mut client]);
    assert_eq!(client.eval("game.Shared.Template.Position.X"), "1");
    server.run(r#"game.Shared.Template.Position = Vector3.new(9, 0, 0)"#);
    server.pass(&mut [&mut client]);
    assert_eq!(client.eval("game.Shared.Template.Position.X"), "9");
}
