use super::*;
use crate::World;

#[test]
fn parents_wait_for_child_on_another_lane() {
    let mut world = World::new();
    let id = 900_000;
    let parent = world.world_root_id();
    world.apply_instance_updates(
        vec![InstanceUpdate::Parent {
            id,
            parent: Some(parent),
        }],
        &[],
        &[],
    );
    world.settle_instance_parents();
    assert_eq!(world.instance_mirror.pending, vec![(id, parent)]);
    world
        .instances_mut()
        .insert_with_id(id, ClassId::Folder, "Late", InstanceComponent::None)
        .unwrap();
    world.settle_instance_parents();
    assert_eq!(world.node(id).unwrap().parent, Some(parent));
    assert!(world.instance_mirror.pending.is_empty());
}

#[test]
fn waiting_property_updates_accumulate_until_creation() {
    let mut world = World::new();
    let mut source = InstanceArena::new();
    let id = 900_001;
    source
        .insert_with_id(
            id,
            ClassId::Sound,
            "Late",
            InstanceComponent::Sound(Default::default()),
        )
        .unwrap();
    for (property, volume, pitch) in [("Volume", 0.25, 1.0), ("PlaybackSpeed", 0.25, 2.0)] {
        if let InstanceComponent::Sound(sound) = &mut source.get_mut(id).unwrap().component {
            sound.volume = volume;
            sound.pitch = pitch;
        }
        for batch in encode(
            &source,
            vec![InstanceUpdate::Change {
                id,
                properties: vec![property.into()],
            }],
            false,
        ) {
            assert!(
                world
                    .apply_instance_updates(batch.updates, &batch.records, &batch.bytes)
                    .is_empty()
            );
        }
    }
    world
        .instances_mut()
        .insert_with_id(
            id,
            ClassId::Sound,
            "Late",
            InstanceComponent::Sound(Default::default()),
        )
        .unwrap();
    world.settle_instance_parents();
    let InstanceComponent::Sound(sound) = &world.node(id).unwrap().component else {
        panic!("expected a sound")
    };
    assert_eq!(sound.volume, 0.25);
    assert_eq!(sound.pitch, 2.0);
    assert!(world.instance_mirror.patches.is_empty());
}

#[test]
fn unchanged_nan_properties_are_compared_by_bits() {
    let a = PropVal::Vector3([f32::NAN, 1.0, 2.0]);
    assert!(same_prop(&a, &a));
    assert!(!same_prop(&a, &PropVal::Vector3([f32::NAN, 1.0, 3.0])));
    let other_nan = f32::from_bits(f32::NAN.to_bits() + 1);
    assert!(!same_prop(
        &PropVal::Float(f32::NAN),
        &PropVal::Float(other_nan)
    ));
}

#[test]
fn replicated_follower_matches_server_world_frame() {
    use crate::instance::object::{ObjectComponent, Pose};
    let mut server = World::new();
    let root = server.world_root_id();
    let at = |x: f32| InstanceComponent::Object(ObjectComponent::at(Pose::at(glam::Vec3::X * x)));
    let parent = server
        .instances_mut()
        .allocate(ClassId::Object, "Parent", at(10.0));
    server
        .instances_mut()
        .set_parent_keeping_local(parent, Some(root))
        .unwrap();
    let child = server
        .instances_mut()
        .allocate(ClassId::Object, "Child", at(1.0));
    server
        .instances_mut()
        .set_parent_keeping_local(child, Some(parent))
        .unwrap();
    let expected = server.instances().world_pose(child).unwrap().position.x;
    assert!((expected - 11.0).abs() < 1e-4);
    let mut client = World::new();
    let client_root = client.world_root_id();
    for batch in encode(
        server.instances(),
        vec![
            InstanceUpdate::Create {
                id: parent,
                parent: Some(client_root),
            },
            InstanceUpdate::Create {
                id: child,
                parent: Some(parent),
            },
        ],
        false,
    ) {
        let problems = client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
        assert!(problems.is_empty(), "{problems:?}");
    }
    let got = client.instances().world_pose(child).unwrap().position.x;
    assert!(
        (got - expected).abs() < 1e-4,
        "client X {got}, server X {expected}"
    );
}

#[test]
fn cloud_replication_includes_high_texture_without_sky() {
    use crate::instance::{CloudsComponent, Environment, EnvironmentComponent};
    let clouds = |cover: f32| {
        let clouds = CloudsComponent {
            high_cover: cover,
            high_image: "asset://Images/high.jpg".into(),
            ..Default::default()
        };
        EnvironmentComponent::new(Environment::Clouds(clouds)).into()
    };
    let mut server = World::new();
    let scenario = server.instances_mut().allocate(
        ClassId::LightingScenario,
        "Noon",
        crate::world::default_component(ClassId::LightingScenario).unwrap(),
    );
    let root = server.world_root_id();
    let instances = server.instances_mut();
    instances
        .set_parent_keeping_local(scenario, Some(root))
        .unwrap();
    instances.add_builtin(scenario, clouds(0.75)).unwrap();
    let mut client = World::new();
    let client_root = client.world_root_id();
    let send = |server: &World, client: &mut World, update: InstanceUpdate| {
        for batch in encode(server.instances(), vec![update], false) {
            let problems =
                client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    };
    send(
        &server,
        &mut client,
        InstanceUpdate::Create {
            id: scenario,
            parent: Some(client_root),
        },
    );
    assert_eq!(client.clouds().unwrap().high_cover, 0.75);
    let sky = client.sky_snapshot().expect("a picture to load");
    assert_eq!(sky.high_clouds, "asset://Images/high.jpg");

    assert!(
        server
            .instances_mut()
            .replace_builtin(scenario, clouds(0.0))
    );
    send(
        &server,
        &mut client,
        InstanceUpdate::Change {
            id: scenario,
            properties: vec!["Clouds.HighCover".into()],
        },
    );
    assert_eq!(client.clouds().unwrap().high_cover, 0.0);
    let sky = client.sky_snapshot().expect("the picture is kept at hand");
    assert_eq!(sky.high_clouds, "asset://Images/high.jpg");
}

#[test]
fn replicated_scenario_detects_added_sky() {
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    let mut server = World::new();
    let root = server.world_root_id();
    let scenario = server.instances_mut().allocate(
        ClassId::LightingScenario,
        "Dusk",
        crate::world::default_component(ClassId::LightingScenario).unwrap(),
    );
    server
        .instances_mut()
        .set_parent_keeping_local(scenario, Some(root))
        .unwrap();
    let mut client = World::new();
    let client_root = client.world_root_id();
    let send = |server: &World, client: &mut World, update: InstanceUpdate| {
        for batch in encode(server.instances(), vec![update], false) {
            let problems =
                client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    };
    send(
        &server,
        &mut client,
        InstanceUpdate::Create {
            id: scenario,
            parent: Some(client_root),
        },
    );
    assert_ne!(
        client.environment_source(ComponentKind::Sky),
        Some(scenario)
    );
    server
        .instances_mut()
        .add_builtin(scenario, BuiltinComponent::default_of(ComponentKind::Sky))
        .unwrap();
    assert_eq!(
        server.environment_source(ComponentKind::Sky),
        Some(scenario)
    );
    send(
        &server,
        &mut client,
        InstanceUpdate::Change {
            id: scenario,
            properties: vec![ComponentKind::Sky.saved_key().into()],
        },
    );
    assert!(client.instances().has_builtin(scenario, ComponentKind::Sky));
    assert_eq!(
        client.environment_source(ComponentKind::Sky),
        Some(scenario)
    );
}

#[test]
fn recreated_instance_excludes_removed_components() {
    use crate::instance::object::{BuiltinComponent, Clickable, ComponentKind};
    let mut server = World::new();
    let root = server.world_root_id();
    let id = server.spawn(crate::world_api::Object::empty());
    server
        .instances_mut()
        .add_builtin(id, BuiltinComponent::Clickable(Clickable::default()))
        .unwrap();
    let mut client = World::new();
    let client_root = client.world_root_id();
    let send = |server: &World, client: &mut World| {
        for batch in encode(
            server.instances(),
            vec![InstanceUpdate::Create {
                id,
                parent: Some(client_root),
            }],
            false,
        ) {
            let problems =
                client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    };
    let _ = root;
    send(&server, &mut client);
    assert!(client.instances().has_builtin(id, ComponentKind::Clickable));
    server
        .instances_mut()
        .remove_builtin(id, ComponentKind::Clickable)
        .unwrap();
    send(&server, &mut client);
    assert!(
        !client.instances().has_builtin(id, ComponentKind::Clickable),
        "the Clickable is gone here too"
    );
}

fn world_with_engine_script() -> (World, InstanceId, InstanceId) {
    let mut world = World::new();
    let interface = world.data_model.get_service(ClassId::EngineUI).unwrap();
    let script = world
        .instances_mut()
        .allocate(ClassId::ModuleScript, "Menu", script("engine"));
    world
        .instances_mut()
        .set_parent(script, Some(interface))
        .unwrap();
    (world, interface, script)
}

fn script(source: &str) -> InstanceComponent {
    InstanceComponent::Script(crate::instance::ScriptComponent {
        source: source.into(),
        ..Default::default()
    })
}

fn source_of(world: &World, id: InstanceId) -> String {
    match &world.node(id).unwrap().component {
        InstanceComponent::Script(script) => script.source.clone(),
        other => panic!("not a script: {other:?}"),
    }
}

fn apply_one(world: &mut World, id: InstanceId, sent: InstanceComponent, update: InstanceUpdate) {
    let mut source = InstanceArena::new();
    source
        .insert_with_id(id, ClassId::ModuleScript, "Menu", sent)
        .unwrap();
    for batch in encode(&source, vec![update], false) {
        world.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
    }
}

#[test]
fn server_cannot_rewrite_engine_interface() {
    let (mut world, interface, menu) = world_with_engine_script();
    let change = InstanceUpdate::Change {
        id: menu,
        properties: vec!["Source".into()],
    };
    apply_one(&mut world, menu, script("hostile"), change);
    assert_eq!(source_of(&world, menu), "engine", "changed");

    let create = InstanceUpdate::Create {
        id: menu,
        parent: Some(interface),
    };
    apply_one(&mut world, menu, script("hostile"), create);
    assert_eq!(source_of(&world, menu), "engine", "made again");

    world.apply_instance_updates(
        vec![
            InstanceUpdate::Parent {
                id: menu,
                parent: Some(world.world_root_id()),
            },
            InstanceUpdate::Destroy { id: menu },
        ],
        &[],
        &[],
    );
    assert_eq!(world.node(menu).unwrap().parent, Some(interface), "moved");
}

#[test]
fn server_instance_cannot_enter_engine_interface() {
    let (mut world, interface, menu) = world_with_engine_script();
    for (id, parent) in [(900_100, interface), (900_101, menu)] {
        let create = InstanceUpdate::Create {
            id,
            parent: Some(parent),
        };
        apply_one(&mut world, id, script("hostile"), create);
        assert_eq!(world.node(id).and_then(|node| node.parent), None, "{id}");
    }
}

#[test]
fn mirrored_update_cannot_reach_engine_interface() {
    use crate::world::replica::ReplicaMirror;
    use asterune_game_protocol::{
        AttributesChange, InstanceShape, ReplicaTarget, ReplicaUpdate, TagsChange,
    };
    let (mut world, interface, menu) = world_with_engine_script();
    let folder = |id, parent| InstanceShape {
        id,
        class: "Folder".into(),
        name: "Hostile".into(),
        parent,
    };
    let root = world.world_root_id();
    let mut mirror = ReplicaMirror::new();
    mirror.apply(
        &mut world,
        Default::default(),
        ReplicaUpdate {
            instances: vec![folder(900_200, interface), folder(900_201, root)],
            parents: vec![(menu, root), (900_201, interface)],
            tags: vec![TagsChange {
                target: ReplicaTarget::Instance(menu),
                tags: vec!["Hostile".into()],
            }],
            attributes: vec![AttributesChange {
                target: ReplicaTarget::Instance(menu),
                attributes: vec![("Hostile".into(), Some("true".into()))],
            }],
            ..Default::default()
        },
    );
    assert!(world.node(900_200).is_none(), "made in it");
    assert_eq!(world.node(900_201).unwrap().parent, Some(root), "moved in");
    let node = world.node(menu).unwrap();
    assert_eq!(node.parent, Some(interface), "moved out");
    assert!(node.tags.is_empty(), "tagged");
    assert!(node.attributes.is_empty(), "given attributes");
}
