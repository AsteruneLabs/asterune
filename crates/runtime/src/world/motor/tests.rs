mod tuning;

use std::collections::HashSet;

use glam::{Quat, Vec3};

use crate::enums::MATERIAL_WATER;
use crate::instance::object::Shape;
use crate::world::motor::tuning::DEFAULT_HITBOX as HITBOX;
use crate::world::motor::{
    CharacterColliderIndex, DEFAULT_WALK_SPEED, GROUND_ACCELERATION, MotorPolicy, MoveInput, Mover,
};
use crate::world::{Aabb, CharacterStateType, PrimitiveCollider, World};

fn floored() -> World {
    let mut world = World::new();
    world.add_floor();
    world
}

fn near(
    index: &CharacterColliderIndex,
    body: &Mover,
    dt: f32,
    translation: Vec3,
) -> Vec<PrimitiveCollider> {
    index.nearby_around(
        body.sweep_bounds(dt, translation),
        <[PrimitiveCollider]>::to_vec,
    )
}

#[test]
fn collider_index_reuse_validation() {
    let collider = PrimitiveCollider {
        object: Some(42),
        body: None,
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        size: Vec3::splat(2.0),
        shape: Shape::Block,
        bounds: Aabb::from_center_size(Vec3::ZERO, Vec3::splat(2.0)),
        mesh: None,
        climbable: false,
    };
    let original = std::sync::Arc::new(vec![collider.clone()]);
    let index = CharacterColliderIndex::new(original.clone());
    assert!(index.matches(&original));
    assert!(index.matches(&std::sync::Arc::new(vec![collider.clone()])));
    let mut moved = collider.clone();
    moved.position.x = 64.0;
    moved.bounds = Aabb::from_center_size(moved.position, moved.size);
    assert!(!index.matches(&std::sync::Arc::new(vec![moved.clone()])));
    let mut rotated = collider.clone();
    rotated.rotation = Quat::from_rotation_y(0.5);
    assert!(!index.matches(&std::sync::Arc::new(vec![rotated])));
    assert!(!index.matches(&std::sync::Arc::new(vec![])));
    assert!(!index.matches(&std::sync::Arc::new(vec![collider, moved.clone()])));
    let updated = CharacterColliderIndex::new(std::sync::Arc::new(vec![moved.clone()]));
    assert!(near(&updated, &Mover::new(Vec3::ZERO), 0.01, Vec3::ZERO).is_empty());
    assert_eq!(
        near(&updated, &Mover::new(moved.position), 0.01, Vec3::ZERO),
        vec![moved]
    );
}

#[test]
fn walk_speed_reaches_default() {
    let world = floored();
    let mut body = Mover::new(Vec3::new(0.0, 0.0, 0.0));
    body.grounded = true;
    for _ in 0..30 {
        body.step(
            1.0 / 240.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    assert!((body.velocity.z - DEFAULT_WALK_SPEED).abs() < 0.05);
}

#[test]
fn ground_acceleration_is_capped() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.step(
        1.0 / 240.0,
        MoveInput {
            direction: Vec3::Z,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert!((body.velocity.z - GROUND_ACCELERATION / 240.0).abs() < 0.001);
}

#[test]
fn diagonal_input_remains_at_walk_speed() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    for _ in 0..30 {
        body.step(
            1.0 / 240.0,
            MoveInput {
                direction: Vec3::new(1.0, 0.0, 1.0),
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    let horizontal = Vec3::new(body.velocity.x, 0.0, body.velocity.z);
    assert!((horizontal.length() - DEFAULT_WALK_SPEED).abs() < 0.05);
}

#[test]
fn lateral_input_follows_camera() {
    let world = floored();

    let mut right = Mover::new(Vec3::ZERO);
    right.grounded = true;
    right.step(
        1.0 / 240.0,
        MoveInput {
            direction: Vec3::X,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert!(right.velocity.x < 0.0, "D must move screen-right");

    let mut left = Mover::new(Vec3::ZERO);
    left.grounded = true;
    left.step(
        1.0 / 240.0,
        MoveInput {
            direction: -Vec3::X,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert!(left.velocity.x > 0.0, "A must move screen-left");

    let mut rotated_right = Mover::new(Vec3::ZERO);
    rotated_right.grounded = true;
    rotated_right.step(
        1.0 / 240.0,
        MoveInput {
            direction: Vec3::X,
            ..Default::default()
        },
        std::f32::consts::FRAC_PI_2,
        &world,
    );
    assert!(rotated_right.velocity.z > 0.0);
}

#[test]
fn turning_reports_yaw_velocity() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    let dt = 1.0 / 240.0;
    let old_yaw = body.yaw;
    body.step(
        dt,
        MoveInput {
            direction: Vec3::X,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert!(body.yaw_velocity < 0.0);
    assert!((body.yaw_velocity - (body.yaw - old_yaw) / dt).abs() < 1e-5);
}

#[test]
fn first_person_body_follows_camera_and_strafes() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.face_camera = true;
    let dt = 1.0 / 240.0;
    let camera_yaw = std::f32::consts::FRAC_PI_2;

    body.step(dt, MoveInput::default(), camera_yaw, &world);
    assert!((body.yaw - camera_yaw).abs() < 1e-5);
    assert!((body.yaw_velocity - camera_yaw / dt).abs() < 1e-3);

    for _ in 0..60 {
        body.step(
            dt,
            MoveInput {
                direction: Vec3::X,
                ..Default::default()
            },
            camera_yaw,
            &world,
        );
    }
    assert!((body.yaw - camera_yaw).abs() < 1e-5);
    assert!(body.velocity.z > 0.5, "did not strafe: {:?}", body.velocity);

    body.face_camera = false;
    body.step(
        dt,
        MoveInput {
            direction: Vec3::X,
            ..Default::default()
        },
        camera_yaw,
        &world,
    );
    assert!(
        body.yaw < camera_yaw,
        "third person should steer toward the wish"
    );
}

#[test]
fn default_jump_power_apex_height() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    let mut highest = 0.0f32;
    for tick in 0..240 {
        body.step(
            1.0 / 240.0,
            MoveInput {
                jump: tick == 0,
                ..Default::default()
            },
            0.0,
            &world,
        );
        highest = highest.max(body.position.y);
    }
    assert!(
        (1.94..2.01).contains(&highest),
        "unexpected jump apex {highest}"
    );
}

fn jump_apex(policy: MotorPolicy, world: &World) -> f32 {
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.policy = policy;
    let mut highest = 0.0f32;
    for tick in 0..240 {
        body.step(
            1.0 / 240.0,
            MoveInput {
                jump: tick == 0,
                ..Default::default()
            },
            0.0,
            world,
        );
        highest = highest.max(body.position.y);
    }
    highest
}

#[test]
fn disabled_jumping_state_prevents_jump() {
    let world = floored();
    let highest = jump_apex(
        MotorPolicy {
            can_jump: false,
            ..MotorPolicy::default()
        },
        &world,
    );
    assert!(highest < 0.01, "jumped to {highest} with Jumping disabled");
}

#[test]
fn jump_height_mode_reaches_configured_height() {
    let world = floored();
    let highest = jump_apex(
        MotorPolicy {
            use_jump_power: false,
            jump_height: 3.0,
            ..MotorPolicy::default()
        },
        &world,
    );
    assert!(
        (2.9..3.2).contains(&highest),
        "unexpected apex {highest} for JumpHeight 3"
    );
}

#[test]
fn requested_jumping_state_jumps() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.policy = MotorPolicy {
        requested_jump: true,
        ..MotorPolicy::default()
    };
    let events = body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    assert_eq!(events.state, CharacterStateType::Jumping);
    assert!(body.velocity.y > 4.7);
}

#[test]
fn platform_stand_and_physics_ignore_input() {
    let world = floored();
    for (policy, state) in [
        (
            MotorPolicy {
                platform_stand: true,
                ..MotorPolicy::default()
            },
            CharacterStateType::PlatformStanding,
        ),
        (
            MotorPolicy {
                passive: Some(CharacterStateType::Physics),
                ..MotorPolicy::default()
            },
            CharacterStateType::Physics,
        ),
    ] {
        let mut body = Mover::new(Vec3::new(0.0, 4.0, 0.0));
        body.policy = policy;
        let mut last = None;
        for _ in 0..240 {
            let events = body.step(
                1.0 / 240.0,
                MoveInput {
                    direction: Vec3::X,
                    jump: true,
                    ..Default::default()
                },
                1.0,
                &world,
            );
            last = Some(events.state);
        }
        assert_eq!(last, Some(state));
        assert!(
            body.position.x.abs() < 1.0e-3,
            "walked while passive: {:?}",
            body.position
        );
        assert!(body.yaw.abs() < 1.0e-3, "turned while passive");
        assert!(
            body.position.y.abs() < 0.05,
            "did not fall to the ground: {:?}",
            body.position
        );
        assert!(body.grounded);
    }
}

#[test]
fn auto_rotate_off_disables_turning() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.policy = MotorPolicy {
        auto_rotate: false,
        ..MotorPolicy::default()
    };
    for _ in 0..60 {
        body.step(
            1.0 / 240.0,
            MoveInput {
                direction: Vec3::X,
                camera_relative: false,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    assert!(body.position.x > 0.5, "still walks: {:?}", body.position);
    assert!(
        body.yaw.abs() < 1.0e-4,
        "turned to face +X with AutoRotate off: {}",
        body.yaw
    );
    assert!(body.move_direction.abs_diff_eq(Vec3::X, 1.0e-5));
}

#[test]
fn reports_movement_states() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    let landed = body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    assert_eq!(landed.state, CharacterStateType::Landed);
    let running = body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    assert_eq!(running.state, CharacterStateType::Running);
    let jumping = body.step(
        1.0 / 240.0,
        MoveInput {
            jump: true,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert_eq!(jumping.state, CharacterStateType::Jumping);
    let mut state = jumping.state;
    for _ in 0..120 {
        state = body
            .step(1.0 / 240.0, MoveInput::default(), 0.0, &world)
            .state;
        if state == CharacterStateType::Freefall {
            break;
        }
    }
    assert_eq!(state, CharacterStateType::Freefall);
}

fn water_world() -> World {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .named("Water".to_owned())
            .size(Vec3::new(11.2, 2.8, 11.2))
            .material(crate::world_api::Material::from_index(MATERIAL_WATER))
            .anchored()
            .at(Vec3::new(0.0, 1.4, 0.0)),
    );
    world
}

#[test]
fn swimming_state_transitions() {
    let world = water_world();
    let mut body = Mover::new(Vec3::new(0.0, 1.96, 0.0));
    let entered = body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    assert_eq!(entered.state, CharacterStateType::Swimming);
    for _ in 0..480 {
        body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    }
    assert!(
        (body.position.y - 1.82).abs() < 0.1,
        "unexpected swim height {}",
        body.position.y
    );
    body.position.x = 7.0;
    let exited = body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    assert_eq!(exited.state, CharacterStateType::Freefall);
}

#[test]
fn swimming_input() {
    let world = water_world();
    let mut body = Mover::new(Vec3::new(0.0, 1.12, 0.0));
    let input = MoveInput {
        direction: Vec3::Z,
        jump: true,
        ..MoveInput::default()
    };
    for _ in 0..60 {
        body.step(1.0 / 240.0, input, 0.0, &world);
    }
    assert!(body.position.y > 1.176, "{}", body.position.y);
    assert!(body.position.z > 0.056, "{}", body.position.z);
    assert_eq!(body.state, CharacterStateType::Swimming);
}

fn truss_world() -> World {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::truss()
            .size(Vec3::new(0.56, 16.8, 0.56))
            .anchored()
            .at(Vec3::new(0.0, 8.4, 0.14)),
    );
    world
}

#[test]
fn truss_climb_on_forward_input() {
    let world = truss_world();
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -0.56));
    let forward = MoveInput {
        direction: Vec3::Z,
        ..Default::default()
    };
    let start_y = body.position.y;
    let mut climbed = false;
    for _ in 0..120 {
        let events = body.step(1.0 / 60.0, forward, 0.0, &world);
        if events.state == CharacterStateType::Climbing {
            climbed = true;
        }
    }
    assert!(climbed, "never entered the Climbing state");
    assert!(
        body.position.y - start_y > 4.0,
        "did not climb: {} -> {}",
        start_y,
        body.position.y
    );
    assert!(body.velocity.y > 0.0, "{:?}", body.velocity);
    assert!(
        body.position.z < -0.14,
        "left the ladder: {:?}",
        body.position
    );
}

#[test]
fn releasing_input_hangs_on_truss() {
    let world = truss_world();
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -0.56));
    for _ in 0..30 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    assert_eq!(body.state, CharacterStateType::Climbing);
    let held_y = body.position.y;
    for _ in 0..30 {
        body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
    }
    assert_eq!(body.state, CharacterStateType::Climbing);
    assert!(
        (body.position.y - held_y).abs() < 0.05,
        "slid on the ladder while idle: {held_y} -> {}",
        body.position.y
    );
}

#[test]
fn truss_climb_down_on_back_input() {
    let world = truss_world();
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -0.56));
    for _ in 0..60 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    let high = body.position.y;
    for _ in 0..20 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: -Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    assert_eq!(body.state, CharacterStateType::Climbing);
    assert!(
        body.position.y < high - 0.28,
        "did not climb down: {high} -> {}",
        body.position.y
    );
}

#[test]
fn jump_detaches_from_truss() {
    let world = truss_world();
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -0.56));
    for _ in 0..30 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    assert_eq!(body.state, CharacterStateType::Climbing);
    let leap = body.step(
        1.0 / 60.0,
        MoveInput {
            jump: true,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert_eq!(leap.state, CharacterStateType::Jumping);
    assert!(
        body.velocity.y > 4.7,
        "no jump impulse: {:?}",
        body.velocity
    );
}

#[test]
fn walks_up_tall_step() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(1.68, 0.56, 0.56))
            .anchored()
            .at(Vec3::new(0.0, 0.28, 0.84)),
    );
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    let mut highest = 0.0f32;
    for _ in 0..30 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
        highest = highest.max(body.position.y);
    }
    assert!(highest >= 0.56);
}

#[test]
fn room_scale_sweeps_thin_walls_and_slides_without_adding_velocity() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(5.6, 2.24, 0.028))
            .anchored()
            .at(Vec3::new(0.0, 1.12, 0.56)),
    );
    let mut body = Mover::new(Vec3::new(0.0, 0.00056, 0.0));
    body.grounded = true;
    let colliders = world.primitive_colliders();
    let accepted = body.move_room_scale(Vec3::new(0.28, 0.0, 1.12), &world, &colliders);
    assert!(accepted.z < 0.4088 && accepted.z > 0.364, "{accepted:?}");
    assert!(
        accepted.x > 0.2772,
        "must slide along the wall: {accepted:?}"
    );
    assert_eq!(
        body.velocity,
        Vec3::ZERO,
        "physical walking is displacement, not extra stick speed"
    );
    for _ in 0..10 {
        body.move_room_scale(Vec3::Z, &world, &colliders);
    }
    assert!(body.position.z < 1.46, "must not creep through the wall");
}

#[test]
fn room_scale_moves_support_under_head_and_can_jump_from_ledge() {
    let mut world = floored();
    let id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(1.68, 0.56, 0.56))
            .anchored()
            .at(Vec3::new(0.0, 0.28, 0.84)),
    );
    let mut body = Mover::new(Vec3::new(0.0, 0.00056, 0.0));
    body.grounded = true;
    let colliders = world.primitive_colliders();
    body.move_room_scale(Vec3::Z * 0.84, &world, &colliders);
    assert!((body.position.z - 0.84).abs() < 0.0028);
    assert!(body.position.y >= 0.56 && body.grounded);
    assert_eq!(body.floor_part(), Some(id));
    // Tracking noise below the sweep solver's threshold must not clear
    // grounded state while the player stands still and presses jump.
    body.move_room_scale(Vec3::X * 5.6e-05, &world, &colliders);
    assert!(body.grounded);
    body.step(
        1.0 / 240.0,
        MoveInput {
            jump: true,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert!(body.velocity.y > 4.7);
    assert!(
        body.position.y > 0.57,
        "jump begins from the actual ledge, not the old room origin"
    );
}

#[test]
fn room_scale_does_not_step_up_in_midair_or_through_ceiling() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(1.68, 0.56, 0.56))
            .anchored()
            .at(Vec3::new(0.0, 0.28, 0.84)),
    );
    let mut airborne = Mover::new(Vec3::new(0.0, 0.14, 0.0));
    airborne.velocity.y = 2.8;
    airborne.move_room_scale(Vec3::Z * 0.84, &world, &world.primitive_colliders());
    assert!(airborne.position.z < 0.4228);
    assert_eq!(airborne.position.y, 0.14);
    assert_eq!(airborne.velocity.y, 2.8);

    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(1.68, 0.028, 0.56))
            .anchored()
            .at(Vec3::new(0.0, 1.54, 0.0)),
    );
    let mut standing = Mover::new(Vec3::new(0.0, 0.00056, 0.0));
    standing.grounded = true;
    standing.move_room_scale(Vec3::Z * 0.84, &world, &world.primitive_colliders());
    assert!(
        standing.position.z < 0.4228,
        "stepped through the roof: {:?}",
        standing.position
    );
    assert!(standing.position.y < 0.0028);
}

#[test]
fn r6_fits_0_57_m_corridor() {
    let mut world = floored();
    let gap = 0.574;
    let wall_thickness = 0.28;
    for side in [-1.0, 1.0] {
        let _id = world.spawn(
            crate::world_api::Object::block()
                .size(Vec3::new(wall_thickness, 1.68, 3.36))
                .anchored()
                .at(Vec3::new(
                    side * (gap * 0.5 + wall_thickness * 0.5),
                    0.84,
                    0.56,
                )),
        );
    }

    let mut body = Mover::new(Vec3::new(0.0, 0.0, -1.4));
    body.grounded = true;
    for _ in 0..90 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                camera_relative: false,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }

    assert!(
        body.position.z > 1.68,
        "source-sized R6 collider snagged in a {gap} m corridor at {:?}",
        body.position
    );
}

#[test]
fn moving_platform_carries_character() {
    let mut world = floored();
    let id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(8.0, 1.0, 8.0))
            .anchored()
            .at(Vec3::new(0.0, 0.5, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(0.0, 1.0, 0.0));
    for _ in 0..4 {
        body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
    }
    {
        let mut at = world.world_pose(id).unwrap();
        at.position.x = 3.0;
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
    assert!((body.position.x - 3.0).abs() < 0.01);
}

#[test]
fn rotating_platform_carries_character() {
    let mut world = floored();
    let id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(10.0, 1.0, 10.0))
            .anchored()
            .at(Vec3::new(0.0, 0.5, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(3.0, 1.0, 0.0));
    for _ in 0..4 {
        body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
    }

    let quarter_turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    {
        let mut at = world.world_pose(id).unwrap();
        at.rotation = quarter_turn;
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);

    assert!(body.position.x.abs() < 0.01, "{:?}", body.position);
    assert!((body.position.z + 3.0).abs() < 0.01, "{:?}", body.position);
    assert!((body.yaw - std::f32::consts::FRAC_PI_2).abs() < 0.01);
    assert!((body.yaw_velocity - std::f32::consts::FRAC_PI_2 * 60.0).abs() < 0.01);
}

#[test]
fn room_scale_preserves_platform_carry_and_jump_momentum() {
    for jump in [false, true] {
        let mut world = floored();
        let id = world.spawn(
            crate::world_api::Object::block()
                .size(Vec3::new(2.8, 0.28, 2.8))
                .anchored()
                .at(Vec3::new(0.0, 0.14, 0.0)),
        );
        let mut body = Mover::new(Vec3::new(0.0, 0.28, 0.0));
        for _ in 0..4 {
            body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
        }
        {
            let mut at = world.world_pose(id).unwrap();
            at.position += Vec3::new(0.028, 0.028, 0.0);
            world.set_object_world_frame(id, "Transform", at).unwrap();
        }
        let events = body.step_with_room_scale(
            1.0 / 60.0,
            MoveInput {
                jump,
                ..Default::default()
            },
            0.0,
            &world,
            &world.primitive_colliders(),
            Vec3::Z * 0.056,
        );
        assert!((events.room_scale_translation - Vec3::Z * 0.056).length() < 0.0014);
        assert!((body.position.z - 0.056).abs() < 0.0014);
        if jump {
            assert!(body.velocity.x > 1.4, "{:?}", body.velocity);
            assert!(body.velocity.y > 5.9, "{:?}", body.velocity);
        } else {
            assert!((body.position - Vec3::new(0.028, 0.30856, 0.056)).length() < 0.0014);
            assert!(body.grounded);
        }
    }
}

#[test]
fn jump_inherits_platform_velocity() {
    let mut world = floored();
    let id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(2.8, 0.28, 2.8))
            .anchored()
            .at(Vec3::new(0.0, 0.14, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(0.84, 0.28, 0.0));
    for _ in 0..4 {
        body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
    }

    {
        let mut at = world.world_pose(id).unwrap();
        at.rotation = Quat::from_rotation_y(0.1);
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    body.step(
        1.0 / 60.0,
        MoveInput {
            jump: true,
            ..Default::default()
        },
        0.0,
        &world,
    );

    assert!(body.velocity.z < -2.8, "{:?}", body.velocity);
    assert!(body.velocity.y > 5.3, "{:?}", body.velocity);
}

#[test]
fn wall_stop_distance_independent_of_facing() {
    fn gap(direction: Vec3) -> f32 {
        let mut world = floored();
        let normal = direction.normalize();
        let id = world.spawn(
            crate::world_api::Object::block()
                .anchored()
                .size(Vec3::new(11.2, 5.6, 0.56))
                .transform(crate::world_api::Transform::new(
                    normal * 3.36 + Vec3::Y * 2.8,
                    Quat::from_rotation_y(normal.x.atan2(normal.z)),
                )),
        );
        let _ = id;
        let mut body = Mover::new(Vec3::ZERO);
        body.grounded = true;
        for _ in 0..240 {
            body.step(
                1.0 / 120.0,
                MoveInput {
                    direction: normal,
                    camera_relative: false,
                    jump: false,
                    auto_jump: false,
                },
                0.0,
                &world,
            );
        }
        let face = 3.36 - 0.28;
        face - body.position.dot(normal)
    }

    let along_z = gap(Vec3::Z);
    let along_x = gap(Vec3::X);
    let diagonal = gap(Vec3::new(1.0, 0.0, 1.0));
    for (name, value) in [("+Z", along_z), ("+X", along_x), ("diagonal", diagonal)] {
        assert!(
            (value - HITBOX.z * 0.5).abs() < 0.014,
            "facing {name}, the character settled {value} m from the wall rather than \
                 its own half-depth {}",
            HITBOX.z * 0.5
        );
    }
}

#[test]
fn character_inside_wall_pushed_out() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(40.0, 20.0, 8.0))
            .anchored()
            .at(Vec3::new(0.0, 10.0, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(0.0, 1.0, -3.0));
    body.grounded = true;
    for _ in 0..120 {
        body.step(
            1.0 / 120.0,
            MoveInput {
                direction: Vec3::Z,
                camera_relative: false,
                jump: false,
                auto_jump: false,
            },
            0.0,
            &world,
        );
    }
    assert!(
        body.position.z <= -4.0 + HITBOX.z * 0.5 + 0.05,
        "the character should end up outside the wall's -Z face, at {:?}",
        body.position
    );
}

#[test]
fn walking_into_loose_part_transfers_momentum() {
    fn shove(size: Vec3, anchored: bool) -> Vec3 {
        let mut world = floored();
        let mut spec = crate::world_api::Object::block().size(size).at(Vec3::new(
            0.0,
            size.y * 0.5,
            1.12 + size.z * 0.5,
        ));
        if anchored {
            spec = spec.anchored();
        }
        let id = world.spawn(spec);
        let mut body = Mover::new(Vec3::ZERO);
        body.grounded = true;
        for _ in 0..120 {
            let events = body.step(
                1.0 / 120.0,
                MoveInput {
                    direction: Vec3::Z,
                    camera_relative: false,
                    jump: false,
                    auto_jump: false,
                },
                0.0,
                &world,
            );
            if let Some((part_id, delta)) = events.pushes.first() {
                assert_eq!(*part_id, id);
                return *delta;
            }
        }
        Vec3::ZERO
    }

    let crate_push = shove(Vec3::new(0.56, 1.12, 0.56), false);
    assert!(
        crate_push.z > 0.84,
        "a light crate should be shoved along, got {crate_push:?}"
    );

    let block_push = shove(Vec3::splat(3.36), false);
    assert!(
        block_push.z > 0.0 && block_push.z < crate_push.z * 0.1,
        "a heavy block should barely move, got {block_push:?} against {crate_push:?}"
    );

    assert_eq!(shove(Vec3::new(0.56, 1.12, 0.56), true), Vec3::ZERO);
}

#[test]
fn tumbling_platform_no_fling() {
    let mut world = floored();
    let id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(10.0, 1.0, 10.0))
            .anchored()
            .at(Vec3::new(0.0, 0.5, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(2.0, 1.0, 3.0));
    for _ in 0..4 {
        body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);
    }
    let before = body.position;

    {
        let mut at = world.world_pose(id).unwrap();
        at.rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    body.step(1.0 / 60.0, MoveInput::default(), 0.0, &world);

    let horizontal_shift =
        Vec3::new(body.position.x - before.x, 0.0, body.position.z - before.z).length();
    assert!(
        horizontal_shift < 0.05,
        "tumbling platform flung the character by {horizontal_shift}: {before:?} -> {:?}",
        body.position
    );
}

#[test]
fn walks_up_wedge_slope() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::wedge()
            .size(Vec3::new(2.24, 1.12, 3.36))
            .anchored()
            .at(Vec3::new(0.0, 0.56, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -2.24));
    body.grounded = true;
    let mut highest = 0.0f32;
    let mut first_rise = None;
    for tick in 0..90 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
        highest = highest.max(body.position.y);
        if first_rise.is_none() && body.position.y > 0.05 {
            first_rise = Some((tick, body.position.y));
        }
    }
    let (_, initial_height) = first_rise.expect("character never reached the ramp");
    assert!(
        initial_height < 1.0,
        "ramp snapped immediately to {initial_height}"
    );
    assert!(highest > 0.84, "character only climbed to {highest}");
}

#[test]
fn walks_up_rotated_block_slope() {
    let mut world = floored();
    let angle = -15.0f32.to_radians();
    world.spawn(
        crate::world_api::Object::block()
            .anchored()
            .size(Vec3::new(2.24, 0.28, 3.36))
            .transform(crate::world_api::Transform::new(
                Vec3::new(0.0, 0.2996, 0.0),
                Quat::from_rotation_x(angle),
            )),
    );
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -2.24));
    body.grounded = true;
    let mut highest = 0.0f32;
    for _ in 0..75 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
        highest = highest.max(body.position.y);
    }
    assert!(highest > 0.56, "character only climbed to {highest}");
    assert!(body.floor_normal.y < 0.999 || body.position.z > 1.68);
}

#[test]
fn max_slope_angle_rejects_steep_wedge() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::wedge()
            .size(Vec3::new(2.24, 3.36, 1.12))
            .anchored()
            .at(Vec3::new(0.0, 1.68, 0.0)),
    );
    let mut body = Mover::new(Vec3::new(0.0, 0.0, -1.4));
    body.grounded = true;
    body.max_slope_angle = 30.0;
    let mut highest = 0.0f32;
    for _ in 0..90 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
        highest = highest.max(body.position.y);
    }
    assert!(
        (-0.703..=-0.697).contains(&body.position.z),
        "walked into or stopped short of steep ramp: {}",
        body.position.z
    );
    assert!(highest < 0.028, "climbed steep ramp to {highest}");
}

#[test]
fn shape_cast_slides_along_rotated_wall() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(20.0, 5.0, 1.0))
            .anchored()
            .transform(crate::world_api::Transform::new(
                Vec3::new(0.0, 2.5, 0.0),
                Quat::from_rotation_y(45.0f32.to_radians()),
            )),
    );
    let colliders = world.primitive_colliders();
    let mut body = Mover::new(Vec3::new(-3.0, 0.0, -3.0));
    body.velocity = Vec3::new(0.0, 0.0, 8.0);
    body.move_horizontal(
        Vec3::new(0.0, 0.0, 8.0),
        &colliders,
        false,
        &world,
        &mut Vec::new(),
    );

    assert!(
        body.position.x < -3.25,
        "did not slide: {:?}",
        body.position
    );
    assert!(
        body.position.z > 0.0,
        "did not advance: {:?}",
        body.position
    );
    assert!(!colliders[1].overlaps_aabb(&Aabb::from_center_size(
        body.body_center(body.position),
        HITBOX
    )));
}

#[test]
fn upward_shape_cast_stops_at_ceiling() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(2.8, 0.28, 2.8))
            .anchored()
            .at(Vec3::new(0.0, 1.82, 0.0)),
    );
    let colliders = world.primitive_colliders();
    let mut body = Mover::new(Vec3::ZERO);
    body.velocity.y = 14.0;
    body.move_vertical(0.84, &colliders);

    assert!((0.277..=0.283).contains(&body.position.y));
    assert_eq!(body.velocity.y, 0.0);
    assert!(!body.grounded);
}

#[test]
fn collider_index_culls_distant_parts() {
    let make = |id, center: Vec3, size: Vec3| PrimitiveCollider {
        object: Some(id),
        body: None,
        position: center,
        rotation: Quat::IDENTITY,
        size,
        shape: Shape::Block,
        bounds: Aabb::from_center_size(center, size),
        mesh: None,
        climbable: false,
    };
    let index = CharacterColliderIndex::new(std::sync::Arc::new(vec![
        make(1, Vec3::new(280.0, 0.0, 0.0), Vec3::splat(1.12)),
        make(2, Vec3::ZERO, Vec3::new(560.0, 0.56, 560.0)),
        make(3, Vec3::new(0.84, 0.56, 0.0), Vec3::splat(0.56)),
        make(4, Vec3::new(280.0, 0.0, 0.0), Vec3::splat(112.0)),
        make(5, Vec3::new(7.0, 0.56, 7.0), Vec3::splat(0.56)),
    ]));
    let nearby = near(&index, &Mover::new(Vec3::ZERO), 1.0 / 240.0, Vec3::ZERO);
    let ids: HashSet<_> = nearby.iter().filter_map(|part| part.object).collect();
    assert!(!ids.contains(&1));
    assert!(ids.contains(&2));
    assert!(ids.contains(&3));
    assert!(!ids.contains(&4));
    assert!(!ids.contains(&5));
}

#[test]
fn collider_index_includes_full_movement_path() {
    let wall = PrimitiveCollider {
        object: Some(1),
        body: None,
        position: Vec3::new(80.0, 2.5, 0.0),
        rotation: Quat::IDENTITY,
        size: Vec3::new(1.0, 5.0, 10.0),
        shape: Shape::Block,
        bounds: Aabb::from_center_size(Vec3::new(80.0, 2.5, 0.0), Vec3::new(1.0, 5.0, 10.0)),
        mesh: None,
        climbable: false,
    };
    let index = CharacterColliderIndex::new(std::sync::Arc::new(vec![wall.clone()]));
    let mut body = Mover::new(Vec3::ZERO);
    assert!(near(&index, &body, 0.1, Vec3::ZERO).is_empty());
    body.velocity = Vec3::X * 1_000.0;
    let nearby = near(&index, &body, 0.1, Vec3::ZERO);
    assert_eq!(nearby, vec![wall.clone()]);
    let (_, hit) = Mover::new(Vec3::ZERO)
        .first_shape_hit(Vec3::ZERO, 0.0, Vec3::X * 100.0, &nearby)
        .expect("the character must still stop at the wall crossed this step");
    assert!(hit.time_of_impact > 0.0 && hit.time_of_impact < 1.0);
    body.velocity = -Vec3::X * 1_000.0;
    let opposing = near(&index, &body, 0.1, Vec3::X * 100.0);
    assert_eq!(
        opposing,
        vec![wall],
        "physical walking must see the wall even when the motor moves back"
    );
}

#[test]
fn block_face_slide_no_penetration() {
    let mut world = floored();
    let _id = world.spawn(
        crate::world_api::Object::block()
            .size(Vec3::new(4.4, 4.0, 4.4))
            .anchored()
            .at(Vec3::new(0.0, 2.0, 6.0)),
    );
    let near_face = 6.0 - 2.2;
    let side_face = 2.2;

    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    let dt = 1.0 / 240.0;
    let mut previous = body.position;
    let mut deepest: f32 = f32::MIN;
    for slice in 0..720 {
        let direction = if slice < 240 {
            Vec3::Z
        } else {
            Vec3::new(1.0, 0.0, 1.0)
        };
        body.step(
            dt,
            MoveInput {
                direction,
                camera_relative: false,
                jump: false,
                auto_jump: false,
            },
            0.0,
            &world,
        );
        if body.position.x < side_face {
            deepest = deepest.max(body.position.z);
            assert!(
                body.position.x >= previous.x - 1.0e-4,
                "slice {slice} went backwards along the face, {} to {}",
                previous.x,
                body.position.x,
            );
        }
        previous = body.position;
    }
    let closest = near_face - (HITBOX.x * HITBOX.x + HITBOX.z * HITBOX.z).sqrt() * 0.5;
    assert!(
        deepest <= near_face - HITBOX.z * 0.5 + 1.0e-3,
        "the character reached {deepest}, which is inside a face at {near_face}",
    );
    assert!(
        deepest >= closest,
        "the character stopped {} metres short of the face it was pressed against",
        near_face - deepest,
    );
}

#[test]
fn wall_slide_from_all_headings() {
    for step in 0..16 {
        let wall_deg = 360.0 * step as f32 / 16.0;
        let turn = Quat::from_rotation_y(wall_deg.to_radians());
        let normal = turn * Vec3::Z;
        let along = turn * Vec3::X;
        for side in [1.0_f32, -1.0] {
            let mut world = floored();
            let _id = world.spawn(
                crate::world_api::Object::block()
                    .size(Vec3::new(112.0, 5.6, 0.56))
                    .anchored()
                    .transform(crate::world_api::Transform::new(
                        normal * 3.36 + Vec3::Y * 2.8,
                        turn,
                    )),
            );
            let wish = (normal + along * side).normalize();
            let mut body = Mover::new(Vec3::ZERO);
            body.grounded = true;
            let dt = 1.0 / 240.0;
            let mut deepest = f32::NEG_INFINITY;
            let mut slowest = f32::INFINITY;
            let mut previous = 0.0_f32;
            for slice in 0..1200 {
                body.step(
                    dt,
                    MoveInput {
                        direction: wish,
                        camera_relative: false,
                        jump: false,
                        auto_jump: false,
                    },
                    0.0,
                    &world,
                );
                let travelled = body.position.dot(along) * side;
                if slice > 480 {
                    let facing = Quat::from_rotation_y(body.yaw);
                    let reach = (facing * Vec3::new(HITBOX.x * 0.5, 0.0, 0.0))
                        .dot(normal)
                        .abs()
                        + (facing * Vec3::new(0.0, 0.0, HITBOX.z * 0.5))
                            .dot(normal)
                            .abs();
                    deepest = deepest.max(body.position.dot(normal) + reach - 3.08);
                    slowest = slowest.min((travelled - previous) / dt);
                }
                previous = travelled;
            }
            let where_ = format!("a wall facing {wall_deg}°, going {side:+}");
            assert!(
                deepest < 2.8e-4,
                "{where_}: the character reached {deepest} m inside it",
            );
            assert!(
                slowest > 2.52,
                "{where_}: the slide dropped to {slowest} m a second",
            );
        }
    }
}

#[test]
fn character_ignores_noncolliding_groups() {
    let walk = |collide: bool| {
        let mut world = floored();
        let wall = world.spawn(
            crate::world_api::Object::block()
                .anchored()
                .size(Vec3::new(5.6, 2.8, 0.28))
                .at(Vec3::new(0.0, 1.4, 1.68)),
        );
        let groups = world.collision_groups_mut();
        groups.create_group("Cars".into()).unwrap();
        groups.create_group("Players".into()).unwrap();
        groups
            .set_collidable("Cars".into(), "Players".into(), collide)
            .unwrap();
        world.set_collision_group(wall, "Cars");
        let mut body = Mover::new(Vec3::ZERO);
        body.grounded = true;
        body.tuning.collision_group = world.collision_groups().index_of("Players");
        for _ in 0..480 {
            body.step(
                1.0 / 240.0,
                MoveInput {
                    direction: Vec3::Z,
                    camera_relative: false,
                    ..Default::default()
                },
                0.0,
                &world,
            );
        }
        body.position.z
    };
    assert!(walk(true) < 1.68, "a wall it collides with stops it");
    assert!(walk(false) > 2.8, "one it does not, it walks through");
}

#[test]
fn root_motion_moves_grounded_character_without_input() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.policy.layer.root_motion = Some(Vec3::new(1.5, 0.0, 0.0));
    let start = body.position;
    for _ in 0..240 {
        body.step(1.0 / 240.0, MoveInput::default(), 0.0, &world);
    }
    let moved = body.position - start;
    assert!(
        (moved.x - 1.5).abs() < 0.05,
        "a second at the animation's 1.5 m/s: {moved}"
    );
    assert!(moved.z.abs() < 1e-3);
}

#[test]
fn layer_without_control_keeps_momentum_and_override_holds_velocity() {
    let world = floored();
    let mut body = Mover::new(Vec3::ZERO);
    body.grounded = true;
    body.velocity = Vec3::new(0.0, 0.0, 10.0);
    body.policy.layer.control = 0.0;
    body.step(
        1.0 / 60.0,
        MoveInput {
            direction: Vec3::X,
            ..Default::default()
        },
        0.0,
        &world,
    );
    assert!(
        (body.velocity.z - 10.0).abs() < 1e-3 && body.velocity.x.abs() < 1e-3,
        "no steering: {}",
        body.velocity
    );
    body.policy.layer = crate::world::motor::MoveLayer {
        velocity: Some(Vec3::new(3.0, 0.0, 0.0)),
        ..Default::default()
    };
    for _ in 0..10 {
        body.step(
            1.0 / 60.0,
            MoveInput {
                direction: Vec3::Z,
                ..Default::default()
            },
            0.0,
            &world,
        );
    }
    assert_eq!(
        body.velocity,
        Vec3::new(3.0, 0.0, 0.0),
        "an override is the velocity"
    );
}
