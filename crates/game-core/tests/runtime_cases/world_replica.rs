use std::collections::BTreeSet;

use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::game;
use asterune_game_core::instance::ecs::FieldValue;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId, ScriptComponent};
use asterune_game_core::reflection::Variant;
use asterune_game_core::serialize::{instance_ids, load_astx_numbered, save_astx};
use asterune_game_core::world::replica::{
    ReplicaMirror, ReplicaPublisher, apply_collection_edits, collection_edits,
};
use asterune_game_core::world::{InterestAnchor, World};
use asterune_game_core::world_api::{Vec3, WorldRead};
use asterune_game_protocol::components::packed;
use asterune_game_protocol::{
    CollectionEdit, ComponentValue, PlayerId, ReplicaTarget, ReplicaUpdate,
};

const HEALTH: &str = r#"return Component.define({
    Current = Component.number(100, { min = 0 }),
    Max = Component.number(100),
})"#;

fn service_id(world: &World, class: ClassId) -> InstanceId {
    WorldRead::new(world).required_service(class).unwrap().id()
}

fn definition(world: &mut World, service: ClassId, name: &str, source: &str) -> InstanceId {
    let parent = service_id(world, service);
    let arena = world.instances_mut();
    let id = arena.allocate(
        ClassId::ComponentDefinition,
        name,
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            disabled: false,
            ..Default::default()
        }),
    );
    arena.set_parent(id, Some(parent)).unwrap();
    id
}

fn part(world: &mut World, name: &str) -> InstanceId {
    world.spawn(asterune_game_core::world_api::Object::block().named(name))
}

fn under(world: &mut World, parent: InstanceId, class: ClassId, name: &str) -> InstanceId {
    let arena = world.instances_mut();
    let id = arena.allocate(class, name, InstanceComponent::None);
    arena.set_parent(id, Some(parent)).unwrap();
    id
}

struct Server {
    world: World,
    publisher: ReplicaPublisher,
    instances: asterune_game_core::world::instance_replica::InstancePublisher,
    place: (Vec<u8>, Vec<InstanceId>),
}

impl Server {
    fn new(build: impl FnOnce(&mut World)) -> Self {
        let mut world = World::new();
        build(&mut world);
        let arena = world.instances();
        let copy = load_astx_numbered(&save_astx(arena).unwrap(), &instance_ids(arena)).unwrap();
        let place = game::client_place_of(copy).unwrap();
        world.instances_mut().sync_component_definitions();
        let mut publisher = ReplicaPublisher::new();
        publisher.set_content(&place.1);
        let mut instances = asterune_game_core::world::instance_replica::InstancePublisher::new();
        instances.set_content(&place.0, &place.1);
        Self {
            world,
            publisher,
            instances,
            place,
        }
    }

    fn send_instances(&mut self, clients: &mut [&mut Client]) {
        let players: Vec<PlayerId> = clients.iter().map(|client| client.player).collect();
        for (player, batches) in self.instances.pass(&self.world, &players) {
            let client = clients
                .iter_mut()
                .find(|client| client.player == player)
                .expect("a passed player");
            for batch in batches {
                let problems = client.world.apply_instance_updates(
                    batch.updates,
                    &batch.records,
                    &batch.bytes,
                );
                assert!(problems.is_empty(), "{problems:?}");
            }
        }
        for client in clients.iter_mut() {
            client.mirror.parts_arrived();
        }
    }

    fn define(&mut self) {
        let messages = self.world.instances_mut().sync_component_definitions();
        assert!(
            messages.iter().all(|message| !message.error),
            "{messages:?}"
        );
    }

    fn pass(&mut self, clients: &mut [&mut Client]) {
        self.define();
        self.send_instances(clients);
        let output = self.publisher.pass(&mut self.world);
        self.world.instances().check_invariants().unwrap();
        for client in clients.iter_mut() {
            client.receive(output.for_player(client.player));
        }
    }

    fn join(&mut self, client: &mut Client) {
        self.instances.forget_player(client.player);
        self.send_instances(&mut [&mut *client]);
        let update = self.publisher.join(&self.world, client.player);
        client.receive(update);
    }
}

struct Client {
    player: PlayerId,
    world: World,
    mirror: ReplicaMirror,
}

impl Client {
    fn before_pages(server: &Server, player: PlayerId) -> Self {
        let (bytes, ids) = &server.place;
        let mut arena = load_astx_numbered(bytes, ids).unwrap();
        arena.use_client_ids();
        Self {
            player,
            world: World::from_instance_arena(RuntimeContext::Client, arena).unwrap(),
            mirror: ReplicaMirror::new(),
        }
    }

    fn new(server: &Server, player: PlayerId) -> Self {
        let (bytes, ids) = &server.place;
        let mut arena = load_astx_numbered(bytes, ids).unwrap();
        arena.use_client_ids();
        let world = World::from_instance_arena(RuntimeContext::Client, arena).unwrap();
        Self {
            player,
            world,
            mirror: ReplicaMirror::new(),
        }
    }

    fn receive(&mut self, update: ReplicaUpdate) {
        let outcome = self.mirror.apply(&mut self.world, self.player, update);
        self.world.settle_instance_parents();
        assert!(
            outcome
                .definition_messages
                .iter()
                .all(|message| !message.error),
            "{:?}",
            outcome.definition_messages
        );
        self.world.instances().check_invariants().unwrap();
    }

    fn number(&self, id: InstanceId, component: &str, field: &str) -> Option<f64> {
        let arena = self.world.instances();
        let key = arena.component_key(component)?;
        let def = arena.components().definition(key)?;
        match arena.component_value(id, key, def.field_index(field)?)? {
            FieldValue::Float(value) => Some(value),
            other => panic!("{field} is {other:?}"),
        }
    }
}

fn number(world: &World, id: InstanceId, component: &str, field: &str) -> f64 {
    let arena = world.instances();
    let key = arena.component_key(component).unwrap();
    let def = arena.components().definition(key).unwrap();
    match arena
        .component_value(id, key, def.field_index(field).unwrap())
        .unwrap()
    {
        FieldValue::Float(value) => value,
        other => panic!("{other:?}"),
    }
}

fn write(world: &mut World, id: InstanceId, component: &str, field: &str, value: f64) {
    let arena = world.instances_mut();
    let key = arena.component_key(component).unwrap();
    if !arena.has_component(id, key) {
        arena.add_component(id, key, &[]).unwrap();
    }
    arena
        .set_component_field_named(id, key, field, FieldValue::Float(value))
        .unwrap();
}

#[test]
fn server_write_replicates() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let zombie = part(&mut server.world, "Zombie");
    let mut a = Client::new(&server, 1);
    let mut b = Client::new(&server, 2);
    server.join(&mut a);
    server.join(&mut b);

    write(&mut server.world, zombie, "Vitality", "Current", 40.0);
    server.pass(&mut [&mut a, &mut b]);
    for client in [&a, &b] {
        assert_eq!(client.number(zombie, "Vitality", "Current"), Some(40.0));
        assert_eq!(client.number(zombie, "Vitality", "Max"), Some(100.0));
    }

    write(&mut server.world, zombie, "Vitality", "Current", 25.0);
    write(&mut server.world, zombie, "Vitality", "Current", 10.0);
    let output = {
        server.define();
        server.publisher.pass(&mut server.world)
    };
    assert_eq!(output.all.changed.len(), 1);
    assert_eq!(output.all.changed[0].mask, 0b01);
    assert_eq!(output.all.changed[0].values, [ComponentValue::Number(10.0)]);
    a.receive(output.for_player(1));
    b.receive(output.for_player(2));
    assert_eq!(a.number(zombie, "Vitality", "Current"), Some(10.0));
    assert_eq!(b.number(zombie, "Vitality", "Current"), Some(10.0));

    server.define();
    assert!(server.publisher.pass(&mut server.world).is_empty());

    write(&mut a.world, zombie, "Vitality", "Current", 99.0);
    write(&mut server.world, zombie, "Vitality", "Current", 5.0);
    server.pass(&mut [&mut a, &mut b]);
    assert_eq!(a.number(zombie, "Vitality", "Current"), Some(5.0));

    {
        let arena = server.world.instances_mut();
        let key = arena.component_key("Vitality").unwrap();
        arena.remove_component(zombie, key).unwrap();
    }
    server.pass(&mut [&mut a, &mut b]);
    assert_eq!(a.number(zombie, "Vitality", "Current"), None);
    assert_eq!(b.number(zombie, "Vitality", "Current"), None);
}

#[test]
fn place_content_carries_components() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
        let storage = service_id(world, ClassId::Shared);
        under(world, storage, ClassId::Folder, "Config");
    });
    let config = server
        .world
        .instances()
        .iter()
        .find(|node| node.name == "Config")
        .unwrap()
        .id;
    let world_root = server.world.world_root_id();
    let folder = under(&mut server.world, world_root, ClassId::Script, "Loose");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    assert!(
        a.world.instances().get(config).is_some(),
        "the content arrived under the server's ids"
    );
    write(&mut server.world, config, "Vitality", "Max", 7.0);
    write(&mut server.world, folder, "Vitality", "Max", 7.0);
    server.define();
    let output = server.publisher.pass(&mut server.world);
    let targets: Vec<ReplicaTarget> = output.all.changed.iter().map(|c| c.target).collect();
    assert_eq!(targets, [ReplicaTarget::Instance(config)]);
    a.receive(output.for_player(1));
    assert_eq!(a.number(config, "Vitality", "Max"), Some(7.0));
}

#[test]
fn server_only_definition_not_replicated() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Server, "Secret", HEALTH);
        definition(
            world,
            ClassId::Shared,
            "Quiet",
            "return Component.define({ A = Component.number(0) }, { replicate = \"None\" })",
        );
    });
    let crate_part = part(&mut server.world, "Crate");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    write(&mut server.world, crate_part, "Secret", "Current", 1.0);
    write(&mut server.world, crate_part, "Quiet", "A", 1.0);
    server.define();
    let output = server.publisher.pass(&mut server.world);
    assert!(output.is_empty(), "{output:?}");
    assert!(
        a.world.instances().component_key("Secret").is_none(),
        "the client never learned the schema"
    );
}

#[test]
fn owner_component_replication() {
    let mut server = Server::new(|world| {
        definition(
            world,
            ClassId::Shared,
            "Ammo",
            "return Component.define({ Rounds = Component.number(6) }, { replicate = \"Owner\" })",
        );
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    server.world.add_player_standing(1, "One", Vec3::ZERO);
    server
        .world
        .add_player_standing(2, "Two", Vec3::new(20.0, 0.0, 0.0));
    let one = server.world.controlled_by(1).unwrap();
    let two = server.world.controlled_by(2).unwrap();
    let mut a = Client::new(&server, 1);
    let mut b = Client::new(&server, 2);
    server.join(&mut a);
    server.join(&mut b);
    write(&mut server.world, one, "Ammo", "Rounds", 3.0);
    write(&mut server.world, two, "Ammo", "Rounds", 4.0);
    write(&mut server.world, one, "Vitality", "Current", 50.0);
    server.pass(&mut [&mut a, &mut b]);
    let (a_one, a_two, b_one, b_two) = (one, two, one, two);
    assert_eq!(a.number(a_one, "Ammo", "Rounds"), Some(3.0));
    assert_eq!(a.number(a_two, "Ammo", "Rounds"), None, "not A's");
    assert_eq!(b.number(b_two, "Ammo", "Rounds"), Some(4.0));
    assert_eq!(b.number(b_one, "Ammo", "Rounds"), None, "not B's");
    assert_eq!(a.number(a_one, "Vitality", "Current"), Some(50.0));
    assert_eq!(b.number(b_one, "Vitality", "Current"), Some(50.0));
}

#[test]
fn late_joiner_receives_state_then_changes() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let zombie = part(&mut server.world, "Zombie");
    let mut early = Client::new(&server, 1);
    server.join(&mut early);
    write(&mut server.world, zombie, "Vitality", "Current", 60.0);
    server
        .world
        .instances_mut()
        .add_tag(zombie, "Enemy")
        .unwrap();
    server
        .world
        .instances_mut()
        .set_attribute(zombie, "Speed", Variant::Float(3.5))
        .unwrap();
    server.pass(&mut [&mut early]);

    let mut late = Client::new(&server, 2);
    server.join(&mut late);
    assert_eq!(late.number(zombie, "Vitality", "Current"), Some(60.0));
    assert!(late.world.instances().has_tag(zombie, "Enemy"));
    assert_eq!(
        late.world.instances().attribute(zombie, "Speed"),
        Some(&Variant::Float(3.5))
    );
    write(&mut server.world, zombie, "Vitality", "Current", 61.0);
    server.pass(&mut [&mut early, &mut late]);
    assert_eq!(late.number(zombie, "Vitality", "Current"), Some(61.0));
    assert_eq!(early.number(zombie, "Vitality", "Current"), Some(61.0));
}

#[test]
fn tags_and_attributes_replicate() {
    let mut server = Server::new(|_| {});
    let crate_part = part(&mut server.world, "Crate");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    {
        let arena = server.world.instances_mut();
        arena.add_tag(crate_part, "Loot").unwrap();
        arena.add_tag(crate_part, "Heavy").unwrap();
        arena
            .set_attribute(crate_part, "Gold", Variant::Int(12))
            .unwrap();
    }
    server.pass(&mut [&mut a]);
    let arena = a.world.instances();
    assert_eq!(arena.tags(crate_part), ["Heavy", "Loot"]);
    assert_eq!(arena.attribute(crate_part, "Gold"), Some(&Variant::Int(12)));
    {
        let arena = server.world.instances_mut();
        arena.remove_tag(crate_part, "Heavy").unwrap();
        arena
            .set_attribute(crate_part, "Gold", Variant::Nil)
            .unwrap();
    }
    server.pass(&mut [&mut a]);
    let arena = a.world.instances();
    assert_eq!(arena.tags(crate_part), ["Loot"]);
    assert_eq!(arena.attribute(crate_part, "Gold"), None);
}

#[test]
fn new_part_replicates_with_components() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    let storage = service_id(&server.world, ClassId::Server);
    let crate_part = {
        let id = server
            .world
            .spawn(asterune_game_core::world_api::Object::block());
        assert!(server.world.set_instance_parent(id, Some(storage)));
        server.world.instances_mut().add_tag(id, "Loot").unwrap();
        id
    };
    write(&mut server.world, crate_part, "Vitality", "Current", 12.0);
    server.pass(&mut [&mut a]);
    let world_root = server.world.world_root_id();
    assert!(
        server
            .world
            .set_instance_parent(crate_part, Some(world_root))
    );
    server.send_instances(&mut [&mut a]);
    server.pass(&mut [&mut a]);
    assert_eq!(a.number(crate_part, "Vitality", "Current"), Some(12.0));
    assert!(a.world.instances().has_tag(crate_part, "Loot"));
}

#[test]
fn change_for_missing_instance_is_held() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    let zombie = part(&mut server.world, "Zombie");
    write(&mut server.world, zombie, "Vitality", "Current", 30.0);
    server.define();
    let output = server.publisher.pass(&mut server.world);
    let outcome = a.mirror.apply(&mut a.world, 1, output.for_player(1));
    assert_eq!(outcome.held, 1);
    server.send_instances(&mut [&mut a]);
    let outcome = a.mirror.retry(&mut a.world, 1);
    assert_eq!((outcome.applied, outcome.held), (1, 0));
    assert_eq!(a.number(zombie, "Vitality", "Current"), Some(30.0));
}

#[test]
fn fields_matched_by_name_across_order_mismatch() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let zombie = part(&mut server.world, "Zombie");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    {
        let storage = service_id(&a.world, ClassId::Shared);
        let id = a
            .world
            .instances()
            .find_first_child(storage, "Vitality", false)
            .unwrap();
        if let Some(node) = a.world.instances_mut().get_mut(id)
            && let InstanceComponent::Script(script) = &mut node.component
        {
            script.source = "return Component.define({ Max = Component.number(100), Current = \
                             Component.number(100) })"
                .into();
        }
    }
    write(&mut server.world, zombie, "Vitality", "Current", 1.0);
    write(&mut server.world, zombie, "Vitality", "Max", 2.0);
    server.pass(&mut [&mut a]);
    assert_eq!(a.number(zombie, "Vitality", "Current"), Some(1.0));
    assert_eq!(a.number(zombie, "Vitality", "Max"), Some(2.0));
    assert_eq!(number(&server.world, zombie, "Vitality", "Max"), 2.0);
}

#[test]
fn thousand_changed_fields_fit_wire_budget() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let parts: Vec<InstanceId> = (0..1000)
        .map(|index| part(&mut server.world, &format!("P{index}")))
        .collect();
    for &id in &parts {
        write(&mut server.world, id, "Vitality", "Current", 1.0);
    }
    server.define();
    server.publisher.pass(&mut server.world);
    for &id in &parts {
        write(&mut server.world, id, "Vitality", "Current", 2.0);
    }
    server.define();
    let output = server.publisher.pass(&mut server.world);
    assert_eq!(output.all.changed.len(), 1000);
    let bytes =
        asterune_game_protocol::encode(&asterune_game_protocol::ServerMessage::Components {
            delivery: 1,
            update: output.all,
        })
        .unwrap();
    assert!(bytes.len() < 16 * 1024, "{} bytes", bytes.len());
}

fn tree_of(world: &World) -> Vec<(String, String)> {
    let arena = world.instances();
    let world_root = world.world_root_id();
    let mut rows: Vec<(String, String)> = arena
        .descendants(world_root)
        .into_iter()
        .filter_map(|id| {
            let node = arena.get(id)?;
            matches!(node.class, ClassId::Terrain | ClassId::Camera)
                .then_some(())
                .map_or(Some(()), |_| None)?;
            Some((arena.full_name(id)?, node.class.name().to_owned()))
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn world_containers_replicate() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let world_root = server.world.world_root_id();
    let zombies = under(&mut server.world, world_root, ClassId::Folder, "Zombies");
    let zombie = {
        let arena = server.world.instances_mut();
        let id = arena.allocate(
            ClassId::Object,
            "Zombie",
            InstanceComponent::Object(Default::default()),
        );
        arena.set_parent(id, Some(zombies)).unwrap();
        id
    };
    let torso = part(&mut server.world, "Torso");
    assert!(server.world.set_instance_parent(torso, Some(zombie)));
    let lamp = part(&mut server.world, "Lamp");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    write(&mut server.world, zombie, "Vitality", "Current", 45.0);
    server.pass(&mut [&mut a]);
    assert_eq!(tree_of(&a.world), tree_of(&server.world));
    assert_eq!(
        a.world.instances().full_name(torso).unwrap(),
        "World.Zombies.Zombie.Torso"
    );
    assert!(
        matches!(
            a.world.instances().get(zombie).unwrap().component,
            InstanceComponent::Object(_)
        ),
        "the group's own record came with it"
    );
    assert_eq!(
        a.number(zombie, "Vitality", "Current"),
        Some(45.0),
        "a component on a Model reaches the client"
    );

    let mut b = Client::before_pages(&server, 2);
    server.join(&mut b);
    b.mirror.retry(&mut b.world, 2);
    assert_eq!(
        tree_of(&b.world),
        tree_of(&server.world),
        "the late joiner has the whole tree"
    );

    server
        .world
        .instances_mut()
        .set_name(zombie, "Ghoul".into())
        .unwrap();
    assert!(server.world.set_instance_parent(lamp, Some(zombie)));
    assert!(server.world.set_instance_parent(torso, Some(world_root)));
    server.pass(&mut [&mut a, &mut b]);
    for client in [&a, &b] {
        assert_eq!(tree_of(&client.world), tree_of(&server.world));
    }
    let _ = server.world.instances_mut().destroy(zombies);
    let deleted: Vec<InstanceId> = vec![lamp];
    server.pass(&mut [&mut a, &mut b]);
    for client in [&mut a, &mut b] {
        client.mirror.forget(&deleted);
        assert_eq!(tree_of(&client.world), tree_of(&server.world));
        assert!(client.world.instances().get(zombie).is_none());
    }
}

#[test]
fn characters_and_scripts_excluded_from_tree() {
    let mut server = Server::new(|_| {});
    server.world.add_player_standing(1, "One", Vec3::ZERO);
    let world_root = server.world.world_root_id();
    under(&mut server.world, world_root, ClassId::Script, "Score");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    server.define();
    let output = server.publisher.pass(&mut server.world);
    assert!(
        output.all.instances.is_empty(),
        "{:?}",
        output.all.instances
    );
    assert!(output.all.parents.is_empty(), "{:?}", output.all.parents);
}

#[test]
fn reference_fields_replicate_as_local_ids() {
    const TRACKING: &str = r#"return Component.define({
        Target = Component.ref(),
        Owner = Component.ref(),
    })"#;
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Tracking", TRACKING);
    });
    server.world.add_player_standing(1, "One", Vec3::ZERO);
    let character = server.world.controlled_by(1).unwrap();
    let turret = part(&mut server.world, "Turret");
    let zombie = part(&mut server.world, "Zombie");
    let secret = {
        let storage = service_id(&server.world, ClassId::Server);
        under(&mut server.world, storage, ClassId::Folder, "Secret")
    };
    let mut a = Client::new(&server, 1);
    server.join(&mut a);

    let set = |world: &mut World, field: &str, target: Option<InstanceId>| {
        let arena = world.instances_mut();
        let key = arena.component_key("Tracking").unwrap();
        if !arena.has_component(turret, key) {
            arena.add_component(turret, key, &[]).unwrap();
        }
        arena
            .set_component_field_named(turret, key, field, FieldValue::Ref(target))
            .unwrap();
    };
    let read = |client: &Client, field: &str| {
        let arena = client.world.instances();
        let key = arena.component_key("Tracking").unwrap();
        let index = arena
            .components()
            .definition(key)
            .unwrap()
            .field_index(field)
            .unwrap();
        match arena.component_value(turret, key, index) {
            Some(FieldValue::Ref(target)) => target.filter(|id| arena.get(*id).is_some()),
            other => panic!("{other:?}"),
        }
    };
    set(&mut server.world, "Target", Some(zombie));
    set(&mut server.world, "Owner", Some(character));
    server.pass(&mut [&mut a]);
    assert_eq!(read(&a, "Target"), Some(zombie), "a part: the server's id");
    assert_eq!(
        read(&a, "Owner"),
        Some(character),
        "a body: the server's id too"
    );
    set(&mut server.world, "Target", Some(secret));
    server.pass(&mut [&mut a]);
    assert_eq!(
        read(&a, "Target"),
        None,
        "what the client never gets reads as nil"
    );
    set(&mut server.world, "Target", None);
    server.pass(&mut [&mut a]);
    assert_eq!(read(&a, "Target"), None);
}

const INVENTORY: &str = r#"return Component.define({
    Items = Component.list(Component.string()),
    Counts = Component.map("string", Component.integer()),
})"#;

fn collection(world: &World, id: InstanceId, field: &str) -> FieldValue {
    let arena = world.instances();
    let key = arena.component_key("Inventory").unwrap();
    let def = arena.components().definition(key).unwrap();
    arena
        .component_value(id, key, def.field_index(field).unwrap())
        .unwrap()
}

fn set_collection(world: &mut World, id: InstanceId, field: &str, value: FieldValue) {
    let arena = world.instances_mut();
    let key = arena.component_key("Inventory").unwrap();
    if !arena.has_component(id, key) {
        arena.add_component(id, key, &[]).unwrap();
    }
    arena
        .set_component_field_named(id, key, field, value)
        .unwrap();
}

fn texts(items: &[&str]) -> FieldValue {
    FieldValue::List(
        items
            .iter()
            .map(|item| FieldValue::String((*item).to_owned()))
            .collect(),
    )
}

#[test]
fn collection_edits_replicate_atomically() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Inventory", INVENTORY);
    });
    let chest = part(&mut server.world, "Chest");
    let mut a = Client::new(&server, 1);
    server.join(&mut a);
    let many: Vec<String> = (0..20).map(|at| format!("item{at}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    set_collection(&mut server.world, chest, "Items", texts(&many));
    server.pass(&mut [&mut a]);
    assert_eq!(collection(&a.world, chest, "Items"), texts(&many));

    let mut fewer = many.clone();
    fewer[3] = "gold";
    fewer.pop();
    set_collection(&mut server.world, chest, "Items", texts(&fewer));
    server.define();
    let output = server.publisher.pass(&mut server.world);
    let ComponentValue::Edits(edits) = &output.all.changed[0].values[0] else {
        panic!("{:?}", output.all.changed[0].values);
    };
    assert_eq!(
        edits,
        &vec![
            CollectionEdit::Set(
                ComponentValue::Int(4),
                ComponentValue::String("gold".into())
            ),
            CollectionEdit::Truncate(19),
        ]
    );
    let packed = packed::encode(&output.all.changed);
    assert_eq!(
        packed::decode(&packed).unwrap(),
        output.all.changed,
        "edits survive the packed encoding"
    );
    a.receive(output.for_player(1));
    assert_eq!(collection(&a.world, chest, "Items"), texts(&fewer));

    let mut b = Client::new(&server, 2);
    server.join(&mut b);
    assert_eq!(collection(&b.world, chest, "Items"), texts(&fewer));
    let counts = |pairs: &[(&str, i64)]| {
        FieldValue::Map(
            pairs
                .iter()
                .map(|(key, value)| {
                    (
                        FieldValue::String((*key).to_owned()),
                        FieldValue::Int(*value),
                    )
                })
                .collect(),
        )
    };
    let big: Vec<(String, i64)> = (0..10).map(|at| (format!("k{at}"), at)).collect();
    let big: Vec<(&str, i64)> = big
        .iter()
        .map(|(key, value)| (key.as_str(), *value))
        .collect();
    set_collection(&mut server.world, chest, "Counts", counts(&big));
    server.pass(&mut [&mut a, &mut b]);
    let mut changed = big.clone();
    changed[0].1 = 99;
    changed.remove(5);
    set_collection(&mut server.world, chest, "Counts", counts(&changed));
    server.pass(&mut [&mut a, &mut b]);
    for client in [&a, &b] {
        assert_eq!(collection(&client.world, chest, "Counts"), counts(&changed));
    }
}

#[test]
fn collection_edits_are_idempotent() {
    let old = texts(&["a", "b", "c", "d", "e", "f"]);
    let new = texts(&["a", "x", "c", "d", "e"]);
    let edits = collection_edits(&old, &new).unwrap();
    assert_eq!(apply_collection_edits(&old, &edits), new);
    assert_eq!(
        apply_collection_edits(&new, &edits),
        new,
        "applied to the new value, nothing changes"
    );
    assert!(
        collection_edits(&texts(&["a"]), &texts(&["b", "c", "d"])).is_none(),
        "when edits say more than the value, the value goes whole"
    );
}

#[test]
fn audience_filters_component_replication() {
    let mut server = Server::new(|world| {
        definition(world, ClassId::Shared, "Vitality", HEALTH);
    });
    let secret = part(&mut server.world, "Secret");
    let mut a = Client::new(&server, 1);
    let mut b = Client::new(&server, 2);
    server.join(&mut a);
    server.join(&mut b);
    server
        .world
        .set_replication_audience(secret, Some(BTreeSet::from([1])));
    write(&mut server.world, secret, "Vitality", "Current", 40.0);
    server.pass(&mut [&mut a, &mut b]);
    assert_eq!(a.number(secret, "Vitality", "Current"), Some(40.0));
    assert_eq!(
        b.number(secret, "Vitality", "Current"),
        None,
        "not in the audience"
    );

    server.world.set_replication_audience(secret, None);
    server.pass(&mut [&mut a, &mut b]);
    assert_eq!(b.number(secret, "Vitality", "Current"), Some(40.0));

    server
        .world
        .set_replication_audience(secret, Some(BTreeSet::from([2])));
    write(&mut server.world, secret, "Vitality", "Current", 30.0);
    server.pass(&mut [&mut a, &mut b]);
    assert_eq!(a.number(secret, "Vitality", "Current"), None);
    assert_eq!(b.number(secret, "Vitality", "Current"), Some(30.0));

    let mut c = Client::new(&server, 3);
    server.join(&mut c);
    assert_eq!(c.number(secret, "Vitality", "Current"), None);
}

#[test]
fn interest_origins_follow_focus_volumes_and_radii() {
    let mut world = World::new();
    world.add_player_standing(1, "One", Vec3::ZERO);
    let tower = part(&mut world, "Tower");
    let lookout = part(&mut world, "Lookout");
    assert_eq!(world.interest_origins(1), vec![(Vec3::ZERO, None)]);
    world.set_focus(1, Some(lookout));
    let lookout_at = world
        .anchor_position(InterestAnchor::Instance(lookout))
        .unwrap();
    world.set_streaming_radius(1, Some(50.0));
    let volume = world.add_interest_volume(1, InterestAnchor::Instance(tower), 10.0);
    let origins = world.interest_origins(1);
    assert_eq!(origins[0], (lookout_at, Some(50.0)));
    assert_eq!(origins[1].1, Some(10.0));
    assert!(world.remove_interest_volume(volume));
    world.set_focus(1, None);
    assert_eq!(world.interest_origins(1), vec![(Vec3::ZERO, Some(50.0))]);
    let world_root = world.world_root_id();
    let folder = under(&mut world, world_root, ClassId::Folder, "Loot");
    let coin = under(&mut world, folder, ClassId::Folder, "Coin");
    world.set_replication_audience(folder, Some(BTreeSet::from([2])));
    assert!(
        !world.audience_admits(coin, 1),
        "an audience covers what is under it"
    );
    assert!(world.audience_admits(coin, 2));
    assert!(world.audience_admits(tower, 1));
}
