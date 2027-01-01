use glam::Vec3;

use crate::enums::{MATERIAL_WATER, PhysicalProperties};
use crate::instance::InstanceId;
use crate::instance::object::Recipe;
use crate::world::World;
use asterune_game_core::world_api::Object;

fn position(world: &World, id: InstanceId) -> Vec3 {
    world.world_pose(id).unwrap().position
}

fn body(world: &World, id: InstanceId) -> &crate::instance::object::RigidBody {
    world.object(id).unwrap().body.as_deref().expect("a body")
}

#[test]
fn loose_part_lands_on_floor() {
    let mut world = World::new();
    world.add_floor();
    let id = world.spawn(
        Object::block()
            .size(Vec3::splat(0.56))
            .at(Vec3::new(0.0, 1.4, 0.0)),
    );
    for _ in 0..120 {
        world.step(1.0 / 60.0);
    }
    assert!((position(&world, id).y - 0.28).abs() < 0.0028);
}

#[test]
fn new_world_has_no_ground() {
    let mut world = World::new();
    assert!(world.colliders().is_empty());
    assert!(world.primitive_colliders().is_empty());

    let id = world.spawn(
        Object::block()
            .size(Vec3::splat(0.56))
            .at(Vec3::new(0.0, 1.4, 0.0)),
    );
    for _ in 0..60 {
        world.step(1.0 / 60.0);
    }
    assert!(position(&world, id).y < -3.0);
}

#[test]
fn non_collidable_parts_fall_through() {
    let mut world = World::new();
    world.add_floor();
    let id = world.spawn(
        Object::block()
            .ghost()
            .size(Vec3::splat(0.56))
            .at(Vec3::new(0.0, 1.4, 0.0)),
    );
    for _ in 0..60 {
        world.step(1.0 / 60.0);
    }
    assert!(position(&world, id).y < -3.0, "{}", position(&world, id).y);
    let fall = body(&world, id).linear_velocity.y;
    assert!(fall < -9.0, "{fall}");
}

fn collision_group_floor_and_cube(world: &mut World) -> InstanceId {
    let floor = world.spawn(
        Object::block()
            .anchored()
            .size(Vec3::new(20.0, 1.0, 20.0))
            .at(Vec3::new(0.0, 20.0, 0.0)),
    );
    world
        .collision_groups_mut()
        .create_group("Ground".to_owned())
        .unwrap();
    world
        .collision_groups_mut()
        .create_group("Balls".to_owned())
        .unwrap();
    world.set_collision_group(floor, "Ground");
    let cube = world.spawn(
        Object::block()
            .size(Vec3::splat(2.0))
            .at(Vec3::new(0.0, 26.0, 0.0)),
    );
    world.set_collision_group(cube, "Balls");
    cube
}

#[test]
fn collision_groups_gate_rapier_contacts() {
    let mut world = World::new();
    let cube = collision_group_floor_and_cube(&mut world);
    assert!(world.collision_groups().are_collidable("Ground", "Balls"));
    for _ in 0..180 {
        world.step(1.0 / 60.0);
    }
    let resting = world.world_pose(cube).unwrap().position.y;
    assert!(
        (resting - 21.5).abs() < 0.2,
        "collidable cube should rest on the floor (~21.5), got {resting}"
    );

    let mut world = World::new();
    let cube = collision_group_floor_and_cube(&mut world);
    world
        .collision_groups_mut()
        .set_collidable("Ground".to_owned(), "Balls".to_owned(), false)
        .unwrap();
    assert!(!world.collision_groups().are_collidable("Ground", "Balls"));
    for _ in 0..180 {
        world.step(1.0 / 60.0);
    }
    let fallen = world.world_pose(cube).unwrap().position.y;
    assert!(
        fallen < 10.0,
        "non-collidable cube should pass through the floor (y<10), got {fallen}"
    );
    assert_eq!(world.collision_group_of(cube), "Balls");
}

fn water_pool(world: &mut World) -> InstanceId {
    world.spawn(
        Object::block()
            .anchored()
            .material(asterune_game_core::world_api::Material::from_index(
                MATERIAL_WATER,
            ))
            .size(Vec3::new(8.4, 5.6, 8.4))
            .at(Vec3::new(0.0, 2.8, 0.0)),
    )
}

fn drop_cube_with_density(world: &mut World, density: f32) -> InstanceId {
    let id = world.spawn(
        Object::block()
            .size(Vec3::splat(0.56))
            .at(Vec3::new(0.0, 4.2, 0.0)),
    );
    world
        .object_mut(id)
        .unwrap()
        .collider
        .as_mut()
        .unwrap()
        .custom_physical_properties = Some(PhysicalProperties::custom(density, 0.3, 0.5, 1.0, 1.0));
    id
}

#[test]
fn low_density_parts_float() {
    let mut world = World::new();
    water_pool(&mut world);
    let cork = drop_cube_with_density(&mut world, 300.0);
    for _ in 0..600 {
        world.step(1.0 / 60.0);
    }
    let y = world.world_pose(cork).unwrap().position.y;
    assert!(y > 4.76, "cork should float near the surface, y={y}");
    assert!(y < 6.16, "cork should not launch out of the water, y={y}");
}

#[test]
fn sea_floats_cube_at_level() {
    let mut world = World::new();
    let sea = world.spawn(Object::recipe(Recipe::Sea).at(Vec3::new(0.0, 3.0, 0.0)));
    assert!(world.object(sea).unwrap().water().is_some());
    let cork = drop_cube_with_density(&mut world, 300.0);
    for _ in 0..600 {
        world.step(1.0 / 60.0);
    }
    let y = world.world_pose(cork).unwrap().position.y;
    assert!((2.7..3.5).contains(&y), "y={y}");
}

fn afloat(wave_size: f32) -> Vec<[f32; 2]> {
    let mut world = World::new();
    let sea = world.spawn(Object::recipe(Recipe::Sea).at(Vec3::new(0.0, 6.0, 0.0)));
    world
        .edit_builtin(
            sea,
            crate::instance::object::ComponentKind::Water,
            "Water.WaveSize",
            |object| object.water_mut().unwrap().look.wave_size = wave_size,
        )
        .unwrap();
    let cork = drop_cube_with_density(&mut world, 300.0);
    let mut heights = Vec::new();
    for step in 0..900 {
        world.advance_clock(1.0 / 60.0);
        world.step(1.0 / 60.0);
        let at = position(&world, cork);
        let surface = world.water_surface_at(at - Vec3::Y * 1.5);
        if step >= 300 {
            heights.push([at.y - surface.expect("water is under it"), at.y - 6.0]);
        }
    }
    heights
}

#[test]
fn floating_part_rides_waves() {
    let spread = |heights: &[[f32; 2]], of: usize| {
        let all = heights.iter().map(|height| height[of]);
        all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
    };
    let (rough, still) = (afloat(0.2), afloat(0.0));
    let (over_surface, over_level) = (spread(&rough, 0), spread(&rough, 1));
    assert!(over_level > 0.6, "{over_level}");
    assert!(
        over_surface < over_level * 0.5,
        "{over_surface} of {over_level}"
    );
    assert!(spread(&still, 1) < 0.03);
}

#[test]
fn water_velocity_drives_current() {
    let mut world = World::new();
    let water = water_pool(&mut world);
    world
        .edit_builtin(
            water,
            crate::instance::object::ComponentKind::Collider,
            "Collider.SurfaceVelocity",
            |object| {
                object.collider.as_mut().unwrap().surface_velocity = Vec3::new(4.48, 0.0, 0.0);
            },
        )
        .unwrap();
    let cork = drop_cube_with_density(&mut world, 300.0);
    for _ in 0..60 {
        world.step(1.0 / 60.0);
    }
    let drift = position(&world, cork).x;
    assert!(drift > 0.84, "current displacement {drift}");
    let speed = body(&world, cork).linear_velocity.x;
    assert!(speed > 1.4, "current velocity {speed}");
    assert_eq!(
        world
            .object(water)
            .unwrap()
            .collider
            .as_ref()
            .unwrap()
            .surface_velocity
            .x,
        4.48
    );
    assert_eq!(
        position(&world, water),
        Vec3::new(0.0, 2.8, 0.0),
        "the water stays put"
    );
}

#[test]
fn water_entry_emits_one_impact() {
    let mut world = World::new();
    water_pool(&mut world);
    let part = drop_cube_with_density(&mut world, 2000.0);
    {
        let mut at = world.world_pose(part).unwrap();
        at.position = Vec3::new(0.0, 7.0, 0.0);
        world.set_object_world_frame(part, "Transform", at).unwrap();
    }
    let mut impacts = Vec::new();
    for _ in 0..90 {
        world.step(1.0 / 60.0);
        impacts.extend(world.drain_water_impacts());
    }
    assert_eq!(impacts.len(), 1, "impact events {impacts:?}");
    assert!(impacts[0].1 > 1.4, "entry speed {}", impacts[0].1);
    assert!((impacts[0].0.y - 5.6).abs() < 0.01, "{}", impacts[0].0);
}

#[test]
fn dense_parts_sink() {
    let mut world = World::new();
    world.add_floor();
    water_pool(&mut world);
    let anvil = drop_cube_with_density(&mut world, 5000.0);
    for _ in 0..600 {
        world.step(1.0 / 60.0);
    }
    let y = world.world_pose(anvil).unwrap().position.y;
    assert!(y < 0.84, "anvil should sink to the floor, y={y}");
}

#[test]
fn loose_parts_collide_and_stack() {
    let mut world = World::new();
    world.spawn(
        Object::block()
            .anchored()
            .at(Vec3::new(0.0, 1.0, 0.0))
            .size(Vec3::new(20.0, 2.0, 20.0)),
    );
    let lower = world.spawn(Object::block().at(Vec3::new(0.0, 5.0, 0.0)).cube(2.0));
    let upper = world.spawn(Object::block().at(Vec3::new(0.0, 9.0, 0.0)).cube(2.0));
    for _ in 0..240 {
        world.step(1.0 / 60.0);
    }
    let (lower, upper) = (position(&world, lower).y, position(&world, upper).y);
    assert!((lower - 3.0).abs() < 0.08, "{lower}");
    assert!((upper - 5.0).abs() < 0.08, "{upper}");
}

#[test]
fn ball_contact_generates_rolling_angular_velocity() {
    let mut world = World::new();
    world.add_floor();
    let id = world.spawn(Object::ball(2.0).at(Vec3::new(0.0, 1.05, 0.0)));
    world
        .object_mut(id)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .linear_velocity = Vec3::new(12.0, 0.0, 0.0);
    for _ in 0..60 {
        world.step(1.0 / 60.0);
    }
    let spin = body(&world, id).angular_velocity;
    assert!(spin.length() > 0.5, "{spin:?}");
    assert!(position(&world, id).x > 2.0, "{}", position(&world, id).x);
}

#[test]
fn loose_wedges_collide_as_convex_hulls() {
    let mut world = World::new();
    world.add_floor();
    let wedges = [
        world.spawn(
            Object::wedge()
                .named("Wedge")
                .at(Vec3::new(-3.0, 8.0, 0.0))
                .cube(2.0),
        ),
        world.spawn(
            Object::corner_wedge()
                .named("CornerWedge")
                .at(Vec3::new(3.0, 8.0, 0.0))
                .cube(2.0),
        ),
    ];
    for _ in 0..240 {
        world.step(1.0 / 60.0);
    }
    for id in wedges {
        let (name, y) = (world.node(id).unwrap().name.clone(), position(&world, id).y);
        assert!(y > 0.4, "{name} fell through at {y}");
        assert!(y < 3.0, "{name} did not settle at {y}");
    }
}

#[test]
fn incremental_entry_lists_match_rebuild() {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let mut made = Vec::new();
    let mut seed = 0x1234_5678_9abc_def1u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for step in 0..200 {
        let roll = next() % 10;
        if roll < 4 || made.len() < 3 {
            let mut spec = Object::block();
            if next() % 2 == 0 {
                spec = spec.anchored();
            }
            if next() % 5 == 0 {
                spec = spec.material(asterune_game_core::world_api::Material::from_index(
                    MATERIAL_WATER,
                ));
            }
            let id =
                world.spawn(spec.at(Vec3::new((next() % 50) as f32, (next() % 40) as f32, 0.0)));
            world.set_instance_parent(id, Some(world_root));
            made.push(id);
        } else if roll < 7 {
            let id = made.swap_remove((next() % made.len() as u64) as usize);
            let _ = world.instances_mut().destroy(id);
        } else {
            let id = made[(next() % made.len() as u64) as usize];
            let below = -150.0;
            if let Some(mut at) = world.world_pose(id) {
                at.position.y = if next() % 2 == 0 { below } else { 20.0 };
                let _ = world.set_object_world_frame(id, "Transform", at);
            }
        }
        world.step(1.0 / 60.0);
        assert!(world.physics_entry_lists_match_a_rebuild(), "step {step}");
    }
}
