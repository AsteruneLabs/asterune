use glam::Vec3;

use crate::instance::InstanceId;
use crate::instance::object::{Recipe, Trigger};
use crate::world::World;
use asterune_game_core::world_api::{Geometry, Object};

const DT: f32 = 1.0 / 60.0;

fn zone(world: &mut World, at: Vec3, size: Vec3) -> InstanceId {
    let id = world.spawn(Object::empty().at(at).with(Geometry::block(size)));
    add_trigger(world, id, Trigger::default());
    id
}

fn add_trigger(world: &mut World, id: InstanceId, trigger: Trigger) {
    let builtin = crate::instance::object::BuiltinComponent::Trigger(trigger);
    world.add_builtin(id, builtin).unwrap();
}

fn step(world: &mut World, frames: usize) -> Vec<(InstanceId, bool)> {
    let mut heard = Vec::new();
    let mut cursor = world.trigger_changes().end();
    for _ in 0..frames {
        world.step(DT);
        world.step_triggers();
        let changes = world.trigger_changes();
        heard.extend(
            changes
                .since(cursor)
                .map(|change| (change.object, change.entered)),
        );
        cursor = changes.end();
    }
    heard
}

fn move_to(world: &mut World, id: InstanceId, at: Vec3) {
    let mut pose = world.world_pose(id).unwrap();
    pose.position = at;
    world.set_object_world_frame(id, "Transform", pose).unwrap();
}

#[test]
fn trigger_emits_one_enter_and_exit_per_crossing() {
    let mut world = World::new();
    zone(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(4.0, 1.0, 4.0),
    );
    let ball = world.spawn(Object::ball(0.5).at(Vec3::new(0.0, 8.0, 0.0)));
    assert_eq!(step(&mut world, 90), [(ball, true), (ball, false)]);
}

#[test]
fn trigger_ignores_static_objects_sensors_and_own_carrier() {
    let mut world = World::new();
    let at = Vec3::new(0.0, 5.0, 0.0);
    world.gravity = 0.0;
    world.spawn(Object::block().anchored().at(at));
    world.spawn(Object::block().ghost().at(at));
    let carrier = world.spawn(Object::block().at(at));
    let zone = zone(&mut world, at, Vec3::splat(4.0));
    world.set_instance_parent(zone, Some(carrier));
    assert_eq!(step(&mut world, 5), []);
    assert_eq!(world.inside_trigger(zone).count(), 0);
}

#[test]
fn resting_contact_skips_trigger_entry() {
    let mut world = World::new();
    let ledge = Object::block().anchored().size(Vec3::new(4.0, 1.0, 4.0));
    let ledge = world.spawn(ledge.at(Vec3::new(0.0, 0.5, 0.0)));
    add_trigger(&mut world, ledge, Trigger::default());
    let crate_ = world.spawn(Object::block().at(Vec3::new(0.0, 1.6, 0.0)));
    assert_eq!(step(&mut world, 240), []);
    let y = world.world_pose(crate_).unwrap().position.y;
    assert!((y - 1.5).abs() < 0.02, "it rests on the ledge: {y}");
}

#[test]
fn trigger_disable_or_removal_emits_exit() {
    let mut world = World::new();
    world.gravity = 0.0;
    let at = Vec3::new(0.0, 5.0, 0.0);
    let zone = zone(&mut world, at, Vec3::splat(4.0));
    let first = world.spawn(Object::block().at(at - Vec3::X));
    let second = world.spawn(Object::block().at(at + Vec3::X));
    let mut entered = step(&mut world, 1);
    entered.sort_unstable();
    assert_eq!(entered, [(first, true), (second, true)]);

    world.instances_mut().destroy(first).unwrap();
    assert_eq!(step(&mut world, 1), [(first, false)]);

    world
        .edit_builtin(
            zone,
            crate::instance::object::ComponentKind::Trigger,
            "Trigger.Enabled",
            |object| object.trigger_mut().unwrap().enabled = false,
        )
        .unwrap();
    assert_eq!(step(&mut world, 1), [(second, false)]);
}

#[test]
fn below_trigger_uses_top_boundary() {
    let mut world = World::new();
    world.gravity = 0.0;
    let floor = world.spawn(Object::empty().at(Vec3::new(0.0, -50.0, 0.0)));
    let below = Trigger {
        below: true,
        ..Trigger::default()
    };
    add_trigger(&mut world, floor, below);
    let far = world.spawn(Object::block().at(Vec3::new(900.0, -49.0, -900.0)));
    assert_eq!(step(&mut world, 1), []);
    move_to(&mut world, far, Vec3::new(900.0, -51.0, -900.0));
    assert_eq!(step(&mut world, 1), [(far, true)]);
}

#[test]
fn below_triggers_use_independent_height_limits() {
    let mut world = World::new();
    world.gravity = 0.0;
    let [upper, lower] = [-10.0, -50.0].map(|y| {
        let floor = world.spawn(Object::empty().at(Vec3::new(0.0, y, 0.0)));
        let below = Trigger {
            below: true,
            ..Trigger::default()
        };
        add_trigger(&mut world, floor, below);
        floor
    });
    let [_, between, under] =
        [0.0, -30.0, -70.0].map(|y| world.spawn(Object::block().at(Vec3::new(5.0, y, 0.0))));
    step(&mut world, 1);
    let held = |trigger| world.inside_trigger(trigger).collect::<Vec<_>>();
    assert_eq!(held(upper), [between, under]);
    assert_eq!(held(lower), [under]);
}

#[test]
fn trigger_zone_tracks_bodies_not_parts() {
    let mut world = World::new();
    let zone = world.spawn(Object::recipe(Recipe::TriggerZone).at(Vec3::new(0.0, 1.0, 0.0)));
    let body = world.add_body("Walker", Vec3::ZERO, true).unwrap();
    assert_eq!(step(&mut world, 3), [(body, true)]);
    assert_eq!(world.inside_trigger(zone).collect::<Vec<_>>(), [body]);
}
