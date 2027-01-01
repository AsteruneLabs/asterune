use glam::Vec3;

use super::floored;
use crate::world::World;
use crate::world::motor::{COLLISION_INNER_BOX, MotorTuning, MoveInput, Mover};

const DT: f32 = 1.0 / 240.0;

fn grounded(world: &World) -> Mover {
    let mut character = Mover::new(Vec3::ZERO);
    for _ in 0..30 {
        character.step(DT, MoveInput::default(), 0.0, world);
    }
    assert!(character.grounded, "the character settles on the floor");
    character
}

fn run(character: &mut Mover, world: &World, ticks: usize, input: impl Fn(usize) -> MoveInput) {
    for tick in 0..ticks {
        character.step(DT, input(tick), 0.0, world);
    }
}

#[test]
fn air_jump_triggers_once_per_flight() {
    let world = floored();
    let mut character = grounded(&world);
    character.tuning.air_jumps = 1;
    let mut apexes = Vec::new();
    let mut highest = 0.0f32;
    for tick in 0..480 {
        let jump = tick == 0 || tick == 60 || tick == 140;
        character.step(
            DT,
            MoveInput {
                jump,
                ..Default::default()
            },
            0.0,
            &world,
        );
        highest = highest.max(character.position.y);
        if tick == 59 || tick == 139 {
            apexes.push(highest);
        }
    }
    let single = {
        let mut plain = grounded(&world);
        let mut top = 0.0f32;
        run(&mut plain, &world, 240, |tick| MoveInput {
            jump: tick == 0,
            ..Default::default()
        });
        for _ in 0..1 {
            top = top.max(plain.position.y);
        }
        top
    };
    let _ = single;
    assert!(
        highest > apexes[0] + 1.5,
        "the second press in the air lifts the character again ({highest} vs {})",
        apexes[0]
    );
    assert!(
        (highest - apexes[1]).abs() < 4.0,
        "only one air jump: {highest} after {}",
        apexes[1]
    );
}

#[test]
fn buffered_jump_happens_on_landing() {
    let world = floored();
    let mut character = grounded(&world);
    character.tuning.jump_buffer = 0.2;
    character.position.y = 2.24;
    character.grounded = false;
    let mut pressed_at = None;
    let mut jumped = false;
    for tick in 0..240 {
        let about_to_land =
            !character.grounded && character.position.y < 0.168 && pressed_at.is_none();
        if about_to_land {
            pressed_at = Some(tick);
        }
        character.step(
            DT,
            MoveInput {
                jump: about_to_land,
                ..Default::default()
            },
            0.0,
            &world,
        );
        if pressed_at.is_some() && character.velocity.y > 2.8 {
            jumped = true;
            break;
        }
    }
    assert!(pressed_at.is_some(), "the press came before landing");
    assert!(jumped, "the buffered press jumped on landing");

    let mut plain = grounded(&world);
    plain.position.y = 2.24;
    plain.grounded = false;
    let mut pressed = false;
    let mut jumped = false;
    for _ in 0..240 {
        let press = !plain.grounded && plain.position.y < 0.168 && !pressed;
        pressed |= press;
        plain.step(
            DT,
            MoveInput {
                jump: press,
                ..Default::default()
            },
            0.0,
            &world,
        );
        if pressed && plain.velocity.y > 2.8 {
            jumped = true;
        }
    }
    assert!(
        !jumped,
        "a press in the air with no buffer is not remembered"
    );
}

#[test]
fn low_deceleration_glides_to_stop() {
    let world = floored();
    let speed_after_release = |deceleration: f32| {
        let mut character = grounded(&world);
        character.tuning.deceleration = deceleration;
        run(&mut character, &world, 120, |_| MoveInput {
            direction: Vec3::Z,
            ..Default::default()
        });
        run(&mut character, &world, 60, |_| MoveInput::default());
        character.velocity.z
    };
    let stops = speed_after_release(MotorTuning::default().deceleration);
    let glides = speed_after_release(2.24);
    assert!(stops.abs() < 0.028, "the default stops dead: {stops}");
    assert!(
        glides > 2.8,
        "a skate keeps most of its speed for a quarter second: {glides}"
    );
}

#[test]
fn hip_height_controls_obstacle_clearance() {
    let mut world = floored();
    let _rail = world.spawn(
        crate::world_api::Object::block()
            .anchored()
            .size(Vec3::new(20.0, 2.0, 1.0))
            .at(Vec3::new(0.0, 1.0, 6.0)),
    );
    world.step(1.0 / 60.0);
    let walk = |hip: f32, step: f32| {
        let mut character = grounded(&world);
        character.tuning.hip_height = hip;
        character.tuning.step_height = step;
        run(&mut character, &world, 600, |_| MoveInput {
            direction: Vec3::Z,
            ..Default::default()
        });
        character.position.z
    };
    assert!(
        walk(0.0, 0.5) < 6.0,
        "a short-legged body is stopped by the rail"
    );
    assert!(
        walk(3.0, 0.5) > 10.0,
        "a body three metres up passes over it"
    );
}

#[test]
fn narrow_gap_accepts_only_inner_box() {
    let mut world = floored();
    for x in [-0.35, 0.35] {
        let _post = world.spawn(
            crate::world_api::Object::block()
                .anchored()
                .size(Vec3::new(0.28, 2.24, 0.28))
                .at(Vec3::new(x, 1.12, 1.68)),
        );
    }
    world.step(1.0 / 60.0);
    let walk = |collision_type: u8| {
        let mut character = grounded(&world);
        character.tuning.collision_type = collision_type;
        run(&mut character, &world, 600, |_| MoveInput {
            direction: Vec3::Z,
            ..Default::default()
        });
        character.position.z
    };
    assert!(walk(0) < 1.68, "a 0.56 m body does not fit a 0.42 m gap");
    assert!(walk(COLLISION_INNER_BOX) > 2.8, "the inner box does");
}

#[test]
fn auto_jump_requires_directional_input() {
    let mut world = floored();
    let _ledge = world.spawn(
        crate::world_api::Object::block()
            .anchored()
            .size(Vec3::new(5.6, 1.12, 5.6))
            .at(Vec3::new(0.0, 0.56, 3.92)),
    );
    world.step(1.0 / 60.0);
    let walk = |auto_jump: bool| {
        let mut character = grounded(&world);
        let mut on_top = f32::NEG_INFINITY;
        for _ in 0..360 {
            character.step(
                DT,
                MoveInput {
                    direction: Vec3::Z,
                    auto_jump,
                    ..Default::default()
                },
                0.0,
                &world,
            );
            if character.position.z > 1.4 {
                on_top = on_top.max(character.position.y);
            }
        }
        (character.position, on_top)
    };
    let (stuck, _) = walk(false);
    assert!(
        stuck.z < 1.12 && stuck.y < 0.28,
        "a keyboard player walks into the ledge: {stuck}"
    );
    let (_, on_top) = walk(true);
    assert!(on_top > 1.092, "touch controls jump onto it: {on_top}");
}

#[test]
fn gravity_and_hitbox_affect_jump_clearance() {
    let world = floored();
    let apex = |scale: f32| {
        let mut character = grounded(&world);
        character.tuning.gravity_scale = scale;
        let mut top = 0.0f32;
        for tick in 0..1200 {
            character.step(
                DT,
                MoveInput {
                    jump: tick == 0,
                    ..Default::default()
                },
                0.0,
                &world,
            );
            top = top.max(character.position.y);
        }
        top
    };
    let normal = apex(1.0);
    let floaty = apex(0.5);
    assert!(
        (floaty / normal - 2.0).abs() < 0.1,
        "half the gravity, twice the height: {normal} vs {floaty}"
    );
    let mut big = Mover::new(Vec3::ZERO);
    big.tuning.hitbox = Vec3::new(6.0, 4.0, 10.0);
    let bounds = big.sweep_bounds(DT, Vec3::ZERO);
    assert!(
        bounds.max.z - bounds.min.z >= 10.0,
        "the sweep covers the whole body"
    );
}

#[test]
fn tilted_sweep_covers_rotated_body() {
    let mut character = Mover::new(Vec3::ZERO);
    character.tuning.hitbox = Vec3::new(2.0, 30.0, 2.0);
    character.up = Vec3::X;
    let bounds = character.sweep_bounds(DT, Vec3::ZERO);
    assert!(
        bounds.max.x >= 30.0,
        "the head of a wall walker is inside its sweep: {bounds:?}"
    );
    character.up = Vec3::NEG_X;
    let bounds = character.sweep_bounds(DT, Vec3::ZERO);
    assert!(
        bounds.min.x <= -30.0,
        "the sweep follows either up direction: {bounds:?}"
    );
}
