use asterune_entities::glam::{Quat, Vec3};

use super::*;
use crate::instance::object::{ComponentKind, EntitySpawner};
use crate::instance::{ClassId, InstanceId};
use crate::system_phase::SystemPhase;
use crate::world::World;
use crate::world_api::Object;

fn spawner(world: &mut World, settings: EntitySpawner) -> InstanceId {
    world.spawn(
        Object::empty()
            .named("Spawner")
            .at(Vec3::new(0.0, 5.0, 0.0))
            .size(Vec3::new(20.0, 10.0, 20.0))
            .with(settings),
    )
}

fn frame(world: &mut World, dt: f32) {
    for phase in SystemPhase::ALL {
        world.run_entity_phase(phase, dt);
    }
}

#[test]
fn builtins_register_in_table_order() {
    let entities = Entities::new();
    let registry = entities.world().registry();
    for (index, name) in BUILTIN_NAMES.iter().enumerate() {
        assert_eq!(
            registry
                .info(asterune_entities::ComponentId(index as u32))
                .name,
            *name
        );
    }
    assert_eq!(entities.ids().transform.0, 0);
    assert_eq!(entities.ids().promotable.0, 12);
}

#[test]
fn spawner_preserves_unrelated_entities() {
    let mut world = World::new();
    let id = spawner(
        &mut world,
        EntitySpawner {
            count: 3,
            ..Default::default()
        },
    );
    frame(&mut world, 1.0 / 60.0);
    let entities = world.entities_mut();
    let owner = entities.owner_for(id);
    entities.world_mut().spawn_batch(
        owner,
        [(Transform::at(Vec3::ZERO), Lifetime { remaining: 100.0 })],
        None,
    );
    let own = |world: &World| {
        let entities = world.entities();
        entities.world().owner_len(owner)
    };
    frame(&mut world, 1.0 / 60.0);
    assert_eq!((own(&world), world.entities().len()), (1, 4));
    let scene = crate::world_api::WorldRead::new(&world);
    let object = scene
        .object(scene.handle::<crate::world_api::Object>(id).unwrap())
        .unwrap();
    assert_eq!(
        object.component::<EntitySpawner>().unwrap().entity_count(),
        3
    );
    world
        .instances_mut()
        .remove_builtin(id, ComponentKind::EntitySpawner)
        .unwrap();
    frame(&mut world, 1.0 / 60.0);
    assert_eq!((own(&world), world.entities().len()), (1, 1));
}

#[test]
fn spawner_maintains_count_and_cleans_up_on_destroy() {
    let mut world = World::new();
    let id = spawner(
        &mut world,
        EntitySpawner {
            count: 5000,
            ..Default::default()
        },
    );
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(world.entities().count_for(id), 5000);
    assert_eq!(world.entities().len(), 5000);
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(world.entities().len(), 5000, "topped up, not doubled");
    world.instances_mut().destroy(id).unwrap();
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(world.entities().len(), 0);
    assert_eq!(world.entities().count_for(id), 0);
}

#[test]
fn reparenting_restores_detached_owner_entities() {
    let mut world = World::new();
    let id = spawner(
        &mut world,
        EntitySpawner {
            count: 100,
            ..Default::default()
        },
    );
    frame(&mut world, 0.0);
    assert_eq!(world.entities().len(), 100);
    world.instances_mut().set_parent(id, None).unwrap();
    frame(&mut world, 0.0);
    assert_eq!(world.entities().len(), 0);
    let root = world.world_root_id();
    world.instances_mut().set_parent(id, Some(root)).unwrap();
    frame(&mut world, 0.0);
    assert_eq!(world.entities().len(), 100);
}

#[test]
fn spawner_edit_restarts_generation() {
    let mut world = World::new();
    let id = spawner(
        &mut world,
        EntitySpawner {
            count: 100,
            ..Default::default()
        },
    );
    frame(&mut world, 0.0);
    let first: Vec<_> = world.entities().world().iter_entities().collect();
    world
        .instances_mut()
        .edit_builtin(id, ComponentKind::EntitySpawner, |object| {
            let spawner = object.entity_spawner_mut().unwrap();
            spawner.count = 40;
            spawner.color = [1.0, 0.0, 0.0];
        });
    frame(&mut world, 0.0);
    assert_eq!(world.entities().len(), 40);
    assert!(first.iter().all(|e| !world.entities().world().contains(*e)));
    assert_eq!(
        world.entities().meshes().len(),
        2,
        "a new mesh handle for the new colour"
    );
}

fn spawned(world: &World) -> Vec<Transform> {
    let entities = world.entities().world();
    entities
        .iter_entities()
        .map(|e| entities.get::<Transform>(e).unwrap())
        .collect()
}

#[test]
fn spawned_entities_fill_and_follow_object_bounds() {
    let mut world = World::new();
    let id = spawner(&mut world, EntitySpawner::default());
    frame(&mut world, 0.0);
    let before = spawned(&world);
    assert_eq!(before.len(), 100);
    let span = |axis: usize| {
        let of = before.iter().map(|t| t.position[axis]);
        (
            of.clone().fold(f32::MAX, f32::min),
            of.fold(f32::MIN, f32::max),
        )
    };
    for (axis, (low, high)) in [(-10.0, 10.0), (0.0, 10.0), (-10.0, 10.0)]
        .into_iter()
        .enumerate()
    {
        let (least, most) = span(axis);
        assert!(least >= low && most <= high, "{axis}: {least}..{most}");
        assert!(most - least > (high - low) * 0.8, "{axis}: {least}..{most}");
    }

    world.instances_mut().set_world_frame(
        id,
        crate::instance::object::Pose {
            position: Vec3::new(100.0, 5.0, 0.0),
            rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        },
    );
    frame(&mut world, 0.0);
    let after = spawned(&world);
    assert_eq!(after.len(), 100);
    for (before, after) in before.iter().zip(&after) {
        let at = before.position;
        let carried = Vec3::new(100.0 + at.z, at.y, -at.x);
        assert!(
            (after.position - carried).length() < 1e-3,
            "{at} went to {}, not {carried}",
            after.position
        );
    }
}

#[test]
fn motion_and_gravity_move_entities_in_metres_per_second() {
    let mut world = World::new();
    let entities = world.entities_mut();
    let e = entities.world_mut().spawn((
        Transform::at(Vec3::new(0.0, 100.0, 0.0)),
        Velocity::moving(Vec3::new(2.0, 0.0, 0.0)),
        Gravity { scale: 1.0 },
    ));
    for _ in 0..60 {
        world.run_entity_phase(SystemPhase::BeforeSimulation, 1.0 / 60.0);
    }
    let t = world.entities().world().get::<Transform>(e).unwrap();
    assert!((t.position.x - 2.0).abs() < 1e-3, "{}", t.position.x);
    let fallen = 100.0 - t.position.y;
    let g = -world.world_gravity().y;
    assert!((fallen - g * 0.5).abs() < g / 60.0, "fell {fallen}");
}

#[test]
fn spawner_replaces_expired_entities() {
    let mut world = World::new();
    let id = spawner(
        &mut world,
        EntitySpawner {
            count: 1000,
            speed: 1.0,
            lifetime: 0.5,
            ..Default::default()
        },
    );
    frame(&mut world, 1.0 / 60.0);
    let first: Vec<_> = world.entities().world().iter_entities().collect();
    for _ in 0..60 {
        frame(&mut world, 1.0 / 60.0);
    }
    assert_eq!(world.entities().count_for(id), 1000);
    assert!(
        first.iter().all(|e| !world.entities().world().contains(*e)),
        "after a second, every half-second entity has gone"
    );
}

#[test]
fn attached_entities_follow_part() {
    let mut world = World::new();
    let part = world.spawn(crate::world_api::Object::block().anchored().transform(
        crate::world_api::Transform::new(
            Vec3::new(10.0, 2.0, 0.0),
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        ),
    ));
    let entities = world.entities_mut();
    let target = entities.attach_target(part);
    let e = entities.world_mut().spawn((
        Transform::IDENTITY,
        AttachedTo {
            instance: target,
            offset_position: Vec3::new(1.0, 0.0, 0.0),
            offset_rotation: Quat::IDENTITY,
            offset_scale: 0.5,
        },
    ));
    world.run_entity_phase(SystemPhase::Render, 0.0);
    let t = world.entities().world().get::<Transform>(e).unwrap();
    assert!(
        (t.position - Vec3::new(10.0, 2.0, -1.0)).length() < 1e-4,
        "{:?}",
        t.position
    );
    assert_eq!(t.scale, 0.5);
}

#[test]
fn entity_systems_are_listed_with_access() {
    let world = World::new();
    let rows = world.entities().schedule_rows();
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["gravity", "motion", "lifetime"]);
    assert!(
        rows.iter()
            .all(|r| r.phase == SystemPhase::BeforeSimulation)
    );
    assert!(rows.iter().all(|r| r.enabled));
    let motion = &rows[1];
    assert_eq!(motion.writes, ["Transform"]);
    assert_eq!(motion.reads, ["Velocity"]);
    assert_eq!(rows.iter().map(|r| r.batch).collect::<Vec<_>>(), [0, 1, 0]);
}

#[test]
fn spawners_save_and_load() {
    let mut world = World::new();
    let settings = EntitySpawner {
        count: 1234,
        shape: crate::instance::object::Shape::Ball as u8,
        color: [0.25, 0.5, 0.75],
        entity_size: Vec3::new(0.2, 0.3, 0.4),
        speed: 3.5,
        spin: 1.5,
        lifetime: 4.0,
        gravity_scale: 0.5,
        enabled: false,
        ..Default::default()
    };
    spawner(&mut world, settings.clone());
    let saved = crate::serialize::save_astx(world.instances()).unwrap();
    let loaded = crate::serialize::load_astx(&saved).unwrap();
    let found = loaded
        .iter()
        .find_map(|node| loaded.object(node.id)?.entity_spawner())
        .expect("the spawner came back");
    assert_eq!(
        *found,
        EntitySpawner {
            stamp: found.stamp,
            ..settings
        }
    );
}

#[test]
fn report_counts_by_owner_and_archetype_never_by_entity() {
    let mut world = World::new();
    let id = spawner(
        &mut world,
        EntitySpawner {
            count: 3000,
            speed: 1.0,
            ..Default::default()
        },
    );
    frame(&mut world, 1.0 / 60.0);
    let report = world.entities().report(world.instances());
    assert_eq!(report.entities, 3000);
    assert_eq!(report.owners.len(), 1);
    assert_eq!(report.owners[0].entities, 3000);
    assert_eq!(report.owners[0].class, "Object");
    assert!(
        report.owners[0].name.ends_with("Spawner"),
        "{}",
        report.owners[0].name
    );
    assert_eq!(report.archetypes.len(), 1);
    assert_eq!(
        report.archetypes[0].components,
        ["Transform", "Mesh", "Velocity"].map(String::from)
    );
    assert!(report.chunks >= 1 && report.cells >= 1);
    assert!(
        report
            .components
            .iter()
            .any(|c| c.name == "Transform" && c.bytes == 3000 * 32)
    );
    assert!(report.phases.iter().any(|p| p.phase == "BeforeSimulation"));
    world.instances_mut().destroy(id).unwrap();
    frame(&mut world, 1.0 / 60.0);
    let report = world.entities().report(world.instances());
    assert_eq!(report.entities, 0);
    assert!(report.owners.is_empty());
}

fn walkers(world: &mut World, n: usize, within: f32, beyond: f32, limit: u32) -> (InstanceId, u32) {
    use crate::entities::{Mesh, Promotable, PromotionTemplate, Velocity};
    let storage = world.data_model.get_service(ClassId::Shared).unwrap();
    let model = world.create_instance(ClassId::Object).unwrap();
    world.node_mut(model).unwrap().name = "Walker".into();
    assert!(world.set_instance_parent(model, Some(storage)));
    let root = world.spawn(crate::world_api::Object::block());
    world.node_mut(root).unwrap().name = "RootPart".into();
    world
        .object_mut(root)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = Vec3::new(0.8, 1.6, 0.6);
    {
        let mut at = world.world_pose(root).unwrap();
        at.position = Vec3::new(0.0, 0.8, 0.0);
        world.set_object_world_frame(root, "Transform", at).unwrap();
    }
    assert!(world.set_instance_parent(root, Some(model)));
    let mut movement = Box::<crate::instance::MovementComponent>::default();
    movement.root = Some(root);
    world
        .add_builtin(
            model,
            crate::instance::object::BuiltinComponent::Movement(movement),
        )
        .unwrap();
    let floor = world.spawn(crate::world_api::Object::block());
    let _ = world.remove_builtin(floor, crate::instance::object::ComponentKind::RigidBody);
    world
        .object_mut(floor)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = Vec3::new(400.0, 2.0, 400.0);
    {
        let mut at = world.world_pose(floor).unwrap();
        at.position = Vec3::new(0.0, -1.0, 0.0);
        world
            .set_object_world_frame(floor, "Transform", at)
            .unwrap();
    }
    let world_root = world.world_root_id();
    assert!(world.set_instance_parent(floor, Some(world_root)));
    let crowd = world.create_instance(ClassId::Folder).unwrap();
    assert!(world.set_instance_parent(crowd, Some(world_root)));
    let entities = world.entities_mut();
    let handle = entities.add_template(PromotionTemplate {
        model,
        within,
        beyond,
        limit,
    });
    let owner = entities.owner_for(crowd);
    let side = (n as f32).sqrt().ceil() as usize;
    entities.world_mut().spawn_batch(
        owner,
        (0..n).map(|i| {
            let (x, z) = ((i % side) as f32, (i / side) as f32);
            (
                Transform::at(Vec3::new(
                    (x - side as f32 / 2.0) * 3.0,
                    0.8,
                    (z - side as f32 / 2.0) * 3.0,
                )),
                Velocity::moving(Vec3::new(0.5, 0.0, 0.0)),
                Mesh {
                    asset: 0,
                    variant: 0,
                },
                Promotable { template: handle },
            )
        }),
        None,
    );
    (crowd, handle)
}

#[test]
fn nearby_walkers_promote_and_demote_by_distance() {
    use crate::entities::Mesh;
    let mut world = World::new();
    let (crowd, _) = walkers(&mut world, 400, 10.0, 14.0, 20);
    world.add_player_standing(1, "Player1", Vec3::ZERO);
    let step = |world: &mut World| {
        frame(world, 1.0 / 60.0);
        world.step(1.0 / 60.0);
    };
    for _ in 0..6 {
        step(&mut world);
    }
    let entities = world.entities();
    assert_eq!(entities.promoted_count(), 20, "the limit");
    assert_eq!(
        entities.count_for(crowd),
        400,
        "promoted ones are still the crowd's"
    );
    let flat = |p: Vec3| (p.x * p.x + p.z * p.z).sqrt();
    let mut promoted_far = 0.0f32;
    let mut waiting_near = f32::MAX;
    let mut query = world
        .entities()
        .world()
        .read_query(&[world.entities().ids().transform], &[]);
    let f = world.entities().fields();
    query.for_each_chunk_ref(world.entities().world(), |chunk| {
        for (entity, at) in chunk.entities().iter().zip(chunk.read(f.position)) {
            match world.entities().promoted_instance(*entity) {
                Some(model) => {
                    promoted_far = promoted_far.max(flat(*at));
                    assert!(world.entities().world().get::<Mesh>(*entity).is_none());
                    assert!(world.node(model).is_some(), "its Model is in the world");
                    assert_eq!(world.entities().promoted_entity(model), Some(*entity));
                }
                None => waiting_near = waiting_near.min(flat(*at)),
            }
        }
    });
    assert!(promoted_far < 10.0, "{promoted_far}");
    assert!(
        waiting_near + 0.01 >= promoted_far - 4.0,
        "a waiting one at {waiting_near} m, a promoted one at {promoted_far} m"
    );
    let models: Vec<InstanceId> = world
        .entities()
        .promotions
        .by_instance
        .keys()
        .copied()
        .collect();
    assert_eq!(models.len(), 20);
    assert!(
        models
            .iter()
            .all(|model| world.movement_in(*model).is_some()),
        "each with its Movement"
    );
    let (walker, model) = world
        .entities()
        .promotions
        .by_instance
        .iter()
        .map(|(m, e)| (*e, *m))
        .min()
        .unwrap();
    let start = world
        .entities()
        .world()
        .get::<Transform>(walker)
        .unwrap()
        .position;
    for _ in 0..60 {
        step(&mut world);
    }
    assert_eq!(world.entities().promoted_instance(walker), Some(model));
    let now = world
        .entities()
        .world()
        .get::<Transform>(walker)
        .unwrap()
        .position;
    assert!(
        now.x - start.x > 0.3 && (now.z - start.z).abs() < 0.1,
        "walked from {start} to {now}"
    );
    world.move_player_to(1, Vec3::new(1.0, 0.0, 0.0));
    step(&mut world);
    assert!(
        world.entities().promotion_events().is_empty(),
        "{:?}",
        world.entities().promotion_events()
    );
    world.move_player_to(1, Vec3::new(180.0, 0.0, 180.0));
    for _ in 0..3 {
        step(&mut world);
    }
    let entities = world.entities();
    assert_eq!(entities.promoted_count(), 0);
    assert_eq!(entities.count_for(crowd), 400);
    for model in models {
        assert!(world.node(model).is_none(), "the Model is gone");
    }
    let mut drawn = 0;
    let mut query = entities
        .world()
        .read_query(&[entities.ids().mesh, entities.ids().velocity], &[]);
    query.for_each_chunk_ref(entities.world(), |chunk| drawn += chunk.len());
    assert_eq!(drawn, 400, "every walker has its mesh and velocity back");
}

#[test]
fn owner_destruction_removes_promoted_models() {
    let mut world = World::new();
    let (crowd, _) = walkers(&mut world, 100, 10.0, 14.0, 0);
    world.add_player_standing(1, "Player1", Vec3::ZERO);
    for _ in 0..4 {
        frame(&mut world, 1.0 / 60.0);
    }
    let promoted = world.entities().promoted_count();
    assert!(promoted > 0);
    let models: Vec<InstanceId> = world
        .entities()
        .promotions
        .by_instance
        .keys()
        .copied()
        .collect();
    world.instances_mut().destroy(crowd).unwrap();
    for _ in 0..2 {
        frame(&mut world, 1.0 / 60.0);
    }
    assert_eq!(world.entities().promoted_count(), 0);
    assert!(models.iter().all(|m| world.node(*m).is_none()));
}

#[test]
fn motion_integrates_small_and_large_spin_to_unit_rotation() {
    let dt = 1.0 / 60.0;
    let initial_rot = Quat::from_rotation_y(0.7);
    let small_spin = Vec3::new(0.8, -1.2, 0.5);
    let large_spin = Vec3::new(25.0, -15.0, 10.0);

    let mut small_world = World::new();
    let small_entity = small_world.entities_mut().world_mut().spawn((
        Transform {
            position: Vec3::new(1.0, 2.0, 3.0),
            rotation: initial_rot,
            scale: 1.0,
        },
        Velocity {
            linear: Vec3::new(6.0, 0.0, -3.0),
            angular: small_spin,
        },
    ));
    small_world.run_entity_phase(SystemPhase::BeforeSimulation, dt);
    let small_tf = small_world
        .entities()
        .world()
        .get::<Transform>(small_entity)
        .expect("small spin entity");
    let expected_small = (Quat::from_scaled_axis(small_spin * dt) * initial_rot).normalize();
    assert!((small_tf.position - Vec3::new(1.1, 2.0, 2.95)).length() < 1e-5);
    assert!((small_tf.rotation.length() - 1.0).abs() < 1e-5);
    assert!(small_tf.rotation.dot(expected_small).abs() > 0.99999);

    let mut large_world = World::new();
    let large_entity = large_world.entities_mut().world_mut().spawn((
        Transform {
            position: Vec3::ZERO,
            rotation: initial_rot,
            scale: 1.0,
        },
        Velocity {
            linear: Vec3::ZERO,
            angular: large_spin,
        },
    ));
    large_world.run_entity_phase(SystemPhase::BeforeSimulation, dt);
    let large_tf = large_world
        .entities()
        .world()
        .get::<Transform>(large_entity)
        .expect("large spin entity");
    let s = large_spin * (0.5 * dt);
    let expected_large =
        (initial_rot + Quat::from_xyzw(s.x, s.y, s.z, 0.0) * initial_rot).normalize();
    assert!((large_tf.rotation.length() - 1.0).abs() < 1e-5);
    assert!(large_tf.rotation.dot(expected_large).abs() > 0.999999);
}

#[test]
fn texture_tint_averages_linear_color() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("half.png");
    let mut picture = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 0, 0, 255]));
    for (x, _, pixel) in picture.enumerate_pixels_mut() {
        match x % 4 {
            0 | 1 => {}
            2 => *pixel = image::Rgba([0, 0, 0, 255]),
            _ => *pixel = image::Rgba([0, 255, 0, 0]),
        }
    }
    picture.save(&path).unwrap();
    let [red, green, blue] = super::picture_tint(path.to_str().unwrap()).unwrap();
    assert!((red - 2.0 / 3.0).abs() < 0.01, "{red}");
    assert_eq!([green, blue], [0.0; 2]);
}
