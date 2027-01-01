use glam::Vec3;

use crate::instance::InstanceId;
use crate::instance::object::{BuiltinComponent, Destructible};
use crate::world::model::World;
use crate::world_api::{Geometry, Object};

const DT: f32 = 1.0 / 60.0;

fn frame(world: &mut World) {
    world.step(DT);
    world.advance_clock(DT);
    world.expire_timed_destroys();
}

fn wall(
    world: &mut World,
    columns: usize,
    rows: usize,
    settings: Destructible,
) -> (InstanceId, Vec<InstanceId>) {
    let size = Vec3::new(columns as f32, rows as f32, 0.5);
    let root = world.spawn(
        Object::empty()
            .named("Wall")
            .at(Vec3::new(0.0, size.y * 0.5, 0.0))
            .with(Geometry::block(size)),
    );
    world
        .add_builtin(root, BuiltinComponent::Destructible(settings))
        .unwrap();
    let mut pieces = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let at = Vec3::new(column as f32 + 0.5 - size.x * 0.5, row as f32 + 0.5, 0.0);
            let piece = world.spawn_under(
                Object::block()
                    .anchored()
                    .size(Vec3::new(1.0, 1.0, 0.5))
                    .at(at)
                    .named(format!("Piece{}", pieces.len())),
                root,
            );
            pieces.push(piece);
        }
    }
    (root, pieces)
}

fn loose(world: &World, piece: InstanceId) -> bool {
    world
        .object(piece)
        .is_some_and(|object| object.body.is_some())
}

#[test]
fn damage_falls_off_with_distance_and_adds_up() {
    let mut world = World::new();
    let settings = Destructible {
        strength: 100.0,
        collapse: false,
        ..Destructible::default()
    };
    let (root, pieces) = wall(&mut world, 4, 2, settings);
    let corner = world.world_pose(pieces[0]).unwrap().position;
    assert_eq!(
        world.damage_destructible(root, corner, 150.0, Some(1.25), None),
        1
    );
    assert!(loose(&world, pieces[0]));
    assert_eq!(
        world.instances().get(pieces[0]).unwrap().parent,
        world.instances().get(root).unwrap().parent
    );
    assert!(
        world
            .world_pose(pieces[0])
            .unwrap()
            .position
            .distance(corner)
            < 1.0e-4,
        "it breaks off where it was"
    );
    assert_eq!(world.destructible_pieces(root).len(), 7);
    assert_eq!(
        world.damage_destructible(root, corner, 150.0, Some(1.25), None),
        0,
        "60 of 100"
    );
    assert_eq!(
        world.damage_destructible(root, corner, 150.0, Some(1.25), None),
        0,
        "90 of 100"
    );
    assert_eq!(
        world.damage_destructible(root, corner, 150.0, Some(1.25), None),
        2,
        "120: both neighbours"
    );
    assert!(loose(&world, pieces[1]) && loose(&world, pieces[4]));
    assert!(
        !loose(&world, pieces[5]),
        "the diagonal piece, 1.41 m away, is out of reach"
    );
    let events: Vec<_> = world.break_events().since(0).copied().collect();
    assert_eq!(
        events.iter().map(|event| event.pieces).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(
        events
            .iter()
            .all(|event| event.object == root && event.position == corner)
    );
}

#[test]
fn collapse_drops_pieces_left_hanging() {
    for (collapse, expected) in [(true, 3), (false, 1)] {
        let mut world = World::new();
        let (root, pieces) = wall(
            &mut world,
            1,
            3,
            Destructible {
                collapse,
                ..Destructible::default()
            },
        );
        let bottom = world.world_pose(pieces[0]).unwrap().position;
        assert_eq!(
            world.damage_destructible(root, bottom, 1000.0, Some(0.1), None),
            expected,
            "collapse {collapse}"
        );
    }
    let mut world = World::new();
    let (root, pieces) = wall(&mut world, 2, 2, Destructible::default());
    let bottom = world.world_pose(pieces[0]).unwrap().position;
    assert_eq!(
        world.damage_destructible(root, bottom, 1000.0, Some(0.1), None),
        1
    );
    assert!(!loose(&world, pieces[2]), "held up through its neighbour");
}

#[test]
fn shattering_keeps_at_most_max_debris() {
    let mut world = World::new();
    let settings = Destructible {
        max_debris: 3,
        ..Destructible::default()
    };
    let (root, pieces) = wall(&mut world, 4, 2, settings);
    assert_eq!(world.shatter_destructible(root), 8);
    assert!(world.destructible_pieces(root).is_empty());
    let alive: Vec<bool> = pieces
        .iter()
        .map(|&piece| world.instances().get(piece).is_some())
        .collect();
    assert_eq!(alive.iter().filter(|&&alive| alive).count(), 3);
    assert_eq!(&alive[5..], &[true, true, true], "the oldest go first");
}

#[test]
fn debris_expires_after_lifetime() {
    let mut world = World::new();
    let settings = Destructible {
        debris_lifetime: 0.5,
        collapse: false,
        ..Destructible::default()
    };
    let (root, pieces) = wall(&mut world, 2, 1, settings);
    let at = world.world_pose(pieces[0]).unwrap().position;
    world.damage_destructible(root, at, 1000.0, Some(0.1), None);
    for _ in 0..20 {
        frame(&mut world);
    }
    assert!(
        world.instances().get(pieces[0]).is_some(),
        "a third of a second in"
    );
    for _ in 0..30 {
        frame(&mut world);
    }
    assert!(
        world.instances().get(pieces[0]).is_none(),
        "gone after half a second"
    );
    assert!(
        world.instances().get(pieces[1]).is_some(),
        "unbroken pieces are not debris"
    );
}

#[test]
fn explosion_breaks_pieces_in_reach() {
    let mut world = World::new();
    let (root, pieces) = wall(
        &mut world,
        4,
        1,
        Destructible {
            strength: 50.0,
            collapse: false,
            ..Destructible::default()
        },
    );
    let explosion = world
        .create_instance(crate::instance::ClassId::Explosion)
        .unwrap();
    if let Some(crate::instance::InstanceComponent::Explosion(blast)) = world
        .instances_mut()
        .get_mut(explosion)
        .map(|node| &mut node.component)
    {
        blast.position = Vec3::new(-2.0, 0.5, 0.0);
        blast.blast_radius = 2.0;
        blast.blast_pressure = 100_000.0;
    }
    let world_root = world.world_root_id();
    world
        .instances_mut()
        .set_parent(explosion, Some(world_root))
        .unwrap();
    world.step(DT);
    assert!(loose(&world, pieces[0]));
    assert!(!loose(&world, pieces[1]) && !loose(&world, pieces[3]));
    assert_eq!(world.destructible_pieces(root).len(), 3);
}

#[test]
fn only_destructibles_take_damage() {
    let mut world = World::new();
    let plain = world.spawn(Object::block().anchored());
    assert_eq!(
        world.damage_destructible(plain, Vec3::ZERO, 1.0e6, None, None),
        0
    );
    assert_eq!(world.shatter_destructible(plain), 0);
    assert!(world.destructible_pieces(plain).is_empty());
    let (root, _) = wall(&mut world, 1, 1, Destructible::default());
    for bad in [f32::NAN, -5.0, 0.0] {
        assert_eq!(
            world.damage_destructible(root, Vec3::new(0.0, 0.5, 0.0), bad, None, None),
            0,
            "{bad}"
        );
    }
}

#[test]
fn fragments_inherit_parent_motion() {
    let mut world = World::new();
    let (root, pieces) = wall(&mut world, 2, 1, Destructible::default());
    world
        .add_builtin(
            root,
            BuiltinComponent::RigidBody(Box::new(crate::instance::object::RigidBody {
                linear_velocity: Vec3::new(10.0, 0.0, 0.0),
                angular_velocity: Vec3::new(0.0, 2.0, 0.0),
                ..Default::default()
            })),
        )
        .unwrap();
    world.shatter_destructible(root);
    for piece in pieces {
        let at = world.world_pose(piece).unwrap().position - Vec3::new(0.0, 0.5, 0.0);
        let body = world.object(piece).unwrap().body.as_deref().unwrap();
        let expected = Vec3::new(10.0 + at.x.signum(), 0.0, -2.0 * at.x);
        assert!(
            body.linear_velocity.distance(expected) < 1.0e-4,
            "{} vs {expected}",
            body.linear_velocity
        );
        assert_eq!(body.angular_velocity, Vec3::new(0.0, 2.0, 0.0));
    }
}
