use asterune_physics as _;
use asterune_runtime::World;
use asterune_runtime::instance::InstanceId;
use asterune_runtime::instance::object::{BuiltinComponent, ComponentKind, Destructible};
use asterune_runtime::world_api::{Geometry, Object};
use glam::Vec3;

const DT: f32 = 1.0 / 60.0;

fn wall(world: &mut World, count: usize, settings: Destructible) -> (InstanceId, Vec<InstanceId>) {
    let width = count as f32;
    let root = world.spawn(
        Object::empty()
            .at(Vec3::new(0.0, 0.5, 0.0))
            .with(Geometry::block(Vec3::new(width, 1.0, 0.5))),
    );
    world
        .add_builtin(root, BuiltinComponent::Destructible(settings))
        .unwrap();
    let pieces = (0..count)
        .map(|index| {
            let at = Vec3::new(index as f32 + 0.5 - width * 0.5, 0.5, 0.0);
            world.spawn_under(
                Object::block()
                    .anchored()
                    .size(Vec3::new(1.0, 1.0, 0.5))
                    .at(at),
                root,
            )
        })
        .collect();
    (root, pieces)
}

fn world() -> World {
    World::new()
}

#[test]
fn fracture_detaches_only_broken_piece() {
    let mut world = world();
    let (root, pieces) = wall(
        &mut world,
        3,
        Destructible {
            collapse: false,
            ..Destructible::default()
        },
    );
    let middle = world.world_pose(pieces[1]).unwrap().position;
    world.damage_destructible(root, middle + Vec3::Z * 0.25, 1.0e5, Some(0.3), None);
    for _ in 0..30 {
        world.step(DT);
    }
    assert!(
        world.world_pose(pieces[1]).unwrap().position.y < middle.y - 0.5,
        "the broken piece fell"
    );
    for piece in [pieces[0], pieces[2]] {
        assert!(
            (world.world_pose(piece).unwrap().position.y - 0.5).abs() < 1.0e-4,
            "the others hold"
        );
    }
}

fn hit(settings: &Destructible, speed: f32, server: bool) -> usize {
    let mut world = world();
    let (root, _) = wall(&mut world, 2, settings.clone());
    let ball = world.spawn(Object::ball(0.6).at(Vec3::new(-0.5, 0.5, 1.0)));
    world
        .object_mut(ball)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .linear_velocity = Vec3::new(0.0, 0.0, -speed);
    world.set_network_owner(ball, Some(1));
    for _ in 0..60 {
        if server {
            world.step(DT);
        } else {
            world.step_owned(DT, 1);
        }
    }
    let ball = world
        .object(ball)
        .unwrap()
        .body
        .as_deref()
        .unwrap()
        .linear_velocity;
    assert!(
        ball.z > -0.1,
        "it struck the wall and did not go through: {ball}"
    );
    2 - world.destructible_pieces(root).len()
}

#[test]
fn fracture_requires_impact_above_threshold() {
    let settings = Destructible {
        strength: 1000.0,
        collapse: false,
        damage_radius: 0.1,
        ..Destructible::default()
    };
    assert_eq!(hit(&settings, 60.0, true), 1, "a fast ball");
    assert_eq!(hit(&settings, 2.0, true), 0, "a slow ball");
    assert_eq!(
        hit(&settings, 60.0, false),
        0,
        "a client never breaks pieces itself"
    );
    let off = Destructible {
        break_on_impact: false,
        ..settings
    };
    assert_eq!(hit(&off, 60.0, true), 0, "BreakOnImpact off");
}

#[test]
fn resting_load_causes_no_damage() {
    let mut world = world();
    let (root, _) = wall(
        &mut world,
        1,
        Destructible {
            strength: 200.0,
            ..Destructible::default()
        },
    );
    let load = Object::block()
        .size(Vec3::new(1.0, 4.0, 0.5))
        .at(Vec3::new(0.0, 3.0, 0.0));
    let load = world.spawn(load);
    world
        .object_mut(load)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .linear_velocity = Vec3::ZERO;
    for _ in 0..240 {
        world.step(DT);
    }
    assert_eq!(world.destructible_pieces(root).len(), 1);
    assert!(
        (world.world_pose(load).unwrap().position.y - 3.0).abs() < 0.05,
        "it rests on the wall"
    );
}

#[test]
fn waking_resting_load_skips_impact() {
    let mut world = world();
    let (root, _) = wall(
        &mut world,
        1,
        Destructible {
            strength: 200.0,
            ..Destructible::default()
        },
    );
    // As above, 57 N·s a solver step: four such hits would break it.
    let load = world.spawn(
        Object::block()
            .size(Vec3::new(1.0, 4.0, 0.5))
            .at(Vec3::new(0.0, 3.0, 0.0)),
    );
    for wake in 0..4 {
        let mut steps = 0;
        while world.sleeping_body_count() == 0 {
            world.step(DT);
            steps += 1;
            assert!(steps < 1200, "the load falls asleep");
        }
        assert!(
            world.apply_impulse(load, Vec3::new(0.0, 0.01, 0.0), Vec3::ZERO),
            "woken"
        );
        for _ in 0..10 {
            world.step(DT);
        }
        assert_eq!(
            world.destructible_pieces(root).len(),
            1,
            "still whole after waking {}",
            wake + 1
        );
    }
}

#[test]
fn initial_resting_contact_skips_impact() {
    let mut world = world();
    let (root, _) = wall(
        &mut world,
        1,
        Destructible {
            strength: 40.0,
            ..Destructible::default()
        },
    );
    world.spawn(
        Object::block()
            .size(Vec3::new(1.0, 4.0, 0.5))
            .at(Vec3::new(0.0, 3.0, 0.0)),
    );
    for _ in 0..60 {
        world.step(DT);
    }
    assert_eq!(world.destructible_pieces(root).len(), 1);
}

#[test]
fn dropped_load_triggers_impact() {
    let mut world = world();
    let (root, _) = wall(
        &mut world,
        1,
        Destructible {
            strength: 40.0,
            ..Destructible::default()
        },
    );
    world.spawn(
        Object::block()
            .size(Vec3::new(1.0, 4.0, 0.5))
            .at(Vec3::new(0.0, 3.5, 0.0)),
    );
    for _ in 0..60 {
        world.step(DT);
    }
    assert!(
        world.destructible_pieces(root).is_empty(),
        "a 0.5 m drop breaks it"
    );
}

#[test]
fn settled_wall_remains_destructible() {
    let mut world = world();
    let (root, pieces) = wall(
        &mut world,
        3,
        Destructible {
            collapse: false,
            ..Destructible::default()
        },
    );
    for _ in 0..30 {
        world.step(DT);
    }
    let start = world.world_pose(pieces[1]).unwrap().position.y;
    assert_eq!(world.shatter_destructible(root), 3);
    for _ in 0..30 {
        world.step(DT);
    }
    for piece in pieces {
        let y = world.world_pose(piece).unwrap().position.y;
        assert!(y < start - 0.5, "piece {piece} fell from {start} to {y}");
    }
}

#[test]
fn enabling_destruction_ignores_existing_contacts() {
    let mut world = world();
    let settings = Destructible {
        strength: 40.0,
        ..Destructible::default()
    };
    let (root, _) = wall(&mut world, 1, settings.clone());
    world
        .remove_builtin(root, ComponentKind::Destructible)
        .unwrap();
    world.spawn(
        Object::block()
            .size(Vec3::new(1.0, 4.0, 0.5))
            .at(Vec3::new(0.0, 3.0, 0.0)),
    );
    for _ in 0..10 {
        world.step(DT);
    }
    world
        .add_builtin(root, BuiltinComponent::Destructible(settings))
        .unwrap();
    for _ in 0..30 {
        world.step(DT);
    }
    assert_eq!(world.destructible_pieces(root).len(), 1);
}

#[test]
fn destructible_added_after_stepping_records_impacts() {
    let mut world = world();
    let ball = world.spawn(Object::ball(0.6).at(Vec3::new(-0.5, 0.5, 1.0)));
    world.step(DT);
    let (root, _) = wall(
        &mut world,
        2,
        Destructible {
            strength: 25.0,
            ..Destructible::default()
        },
    );
    world
        .object_mut(ball)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .linear_velocity = Vec3::new(0.0, 0.0, -20.0);
    for _ in 0..60 {
        world.step(DT);
    }
    assert!(
        world.destructible_pieces(root).len() < 2,
        "enabling Destructible after stepping must enable contact force events"
    );
}
