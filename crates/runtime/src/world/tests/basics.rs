use glam::{EulerRot, Quat, Vec3};

use crate::datamodel::RuntimeContext;
use crate::enums::{MATERIAL_WATER, PhysicalProperties};
use crate::instance::ClassId;
use crate::instance::object::{ComponentKind, Shape};
use crate::serialize;
use crate::world::collision::{Aabb, PrimitiveCollider};
use crate::world::model::World;
use crate::world_api::{Material, Object};

fn collider(
    id: u64,
    position: Vec3,
    rotation: Quat,
    size: Vec3,
    shape: Shape,
) -> PrimitiveCollider {
    PrimitiveCollider::new(Some(id), position, rotation, size, shape, None)
}

#[test]
fn water_parts_not_solid() {
    let mut world = World::new();
    let solid = world.spawn(
        Object::block()
            .anchored()
            .at(Vec3::new(20.0, 3.0, 0.0))
            .cube(4.0),
    );
    let water = world.spawn(
        Object::block()
            .anchored()
            .material(Material::from_index(MATERIAL_WATER))
            .at(Vec3::new(-20.0, 3.0, 0.0))
            .cube(4.0),
    );
    let colliders = world.primitive_colliders();
    assert!(
        colliders.iter().any(|c| c.object == Some(solid)),
        "the solid part must still collide"
    );
    assert!(
        colliders.iter().all(|c| c.object != Some(water)),
        "the water part must not be a solid collider"
    );
}

#[test]
fn water_surface_query() {
    let mut world = World::new();
    world.spawn(
        Object::block()
            .anchored()
            .material(Material::from_index(MATERIAL_WATER))
            .at(Vec3::new(0.0, 4.0, 0.0))
            .size(Vec3::new(12.0, 8.0, 10.0)),
    );
    assert_eq!(world.water_surface_at(Vec3::new(2.0, 5.0, 1.0)), Some(8.0));
    assert_eq!(world.water_surface_at(Vec3::new(7.0, 5.0, 1.0)), None);
    assert_eq!(world.water_surface_at(Vec3::new(2.0, 9.0, 1.0)), None);
}

#[test]
fn mass_from_volume_and_density() {
    let mut world = World::new();
    let block = world.spawn(Object::block().cube(0.56));
    assert!((world.body_of(block).unwrap().mass - 122.9248).abs() < 1e-2);
    let ball = world.spawn(Object::ball(0.56).at(Vec3::new(10.0, 0.0, 0.0)));
    assert!(
        (world.body_of(ball).unwrap().mass
            - (4.0 / 3.0) * std::f32::consts::PI * 0.28f32.powi(3) * 700.0)
            .abs()
            < 1e-2
    );
}

#[test]
fn wedge_shapes_volume_and_round_trip() {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let wedge = world.spawn(Object::wedge().cube(0.56));
    let corner = world.spawn(Object::corner_wedge().cube(0.56).at(Vec3::X * 4.0));
    assert!((world.body_of(wedge).unwrap().mass - 61.4624).abs() < 1e-2);
    assert!((world.body_of(corner).unwrap().mass - 0.56f32.powi(3) / 3.0 * 700.0).abs() < 1e-2);

    let bytes = serialize::save_astx(world.instances()).unwrap();
    let restored = World::from_instance_arena(
        RuntimeContext::Studio,
        serialize::load_astx(&bytes).unwrap(),
    )
    .unwrap();
    let shape = |id| {
        restored
            .object(id)
            .and_then(|o| o.geometry.as_ref())
            .and_then(|g| g.shape())
    };
    assert_eq!(shape(wedge), Some(Shape::Wedge));
    assert_eq!(shape(corner), Some(Shape::CornerWedge));
}

#[test]
fn spawn_aligns_feet_and_facing_with_object() {
    let mut world = World::new();
    let turned = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let pad = world.spawn(Object::block().size(Vec3::new(6.0, 2.0, 6.0)).transform(
        crate::world_api::Transform::new(Vec3::new(10.0, 4.0, 10.0), turned),
    ));
    let (feet, yaw) = world.stand_on(pad).unwrap();
    assert_eq!(feet, Vec3::new(10.0, 5.1, 10.0));
    assert!((yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{yaw}");
}

#[test]
fn spawn_prefers_terrain_except_in_caves() {
    use crate::instance::terrain::TerrainMaterial;
    use crate::instance::terrain::shapes::Shape;
    use crate::terrain::{edit, landscape::flat};
    let mut world = World::new();
    let pad = world.spawn(
        Object::block()
            .at(Vec3::new(0.0, 4.0, 0.0))
            .size(Vec3::new(6.0, 2.0, 6.0)),
    );
    let field = &mut world.terrain_mut().expect("every place has terrain").field;
    let (low, high) = (glam::IVec2::splat(-40), glam::IVec2::splat(40));
    flat(field, low, high, 20.0, TerrainMaterial::GRASS);
    let lifted = world.stand_on(pad).unwrap().0;
    assert!((lifted.y - 20.1).abs() < 0.05, "{lifted}");
    let cave = Shape::Ball {
        center: Vec3::new(0.0, 7.0, 0.0),
        radius: 5.0,
    };
    let field = &mut world.terrain_mut().expect("every place has terrain").field;
    edit::fill(field, &cave, None);
    assert_eq!(world.stand_on(pad).unwrap().0, Vec3::new(0.0, 5.1, 0.0));
}

#[test]
fn rotated_object_bounds_and_round_trip() {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let id = world.spawn(
        Object::cylinder(8.0, 2.0)
            .size(Vec3::new(8.0, 2.0, 4.0))
            .transform(crate::world_api::Transform::new(
                Vec3::ZERO,
                Quat::from_euler(EulerRot::XYZ, 0.0, std::f32::consts::FRAC_PI_2, 0.0),
            )),
    );
    let physical = PhysicalProperties::custom(2.0, 0.8, 0.1, 3.0, 4.0);
    world
        .edit_builtin(
            id,
            ComponentKind::Collider,
            "Collider.CustomPhysicalProperties",
            |object| {
                object.collider.as_mut().unwrap().custom_physical_properties = Some(physical);
            },
        )
        .unwrap();
    world
        .edit_builtin(
            id,
            ComponentKind::RigidBody,
            "RigidBody.AngularVelocity",
            |object| {
                object.body.as_mut().unwrap().angular_velocity = Vec3::Y;
            },
        )
        .unwrap();
    let bounds = world.drawable(id).unwrap().bounds();
    assert!(((bounds.max - bounds.min) - Vec3::new(4.0, 2.0, 8.0)).length() < 1e-4);

    let bytes = serialize::save_astx(world.instances()).unwrap();
    let restored = World::from_instance_arena(
        RuntimeContext::Studio,
        serialize::load_astx(&bytes).unwrap(),
    )
    .unwrap();
    let object = restored.object(id).unwrap();
    assert_eq!(
        object.geometry.as_ref().unwrap().shape(),
        Some(Shape::Cylinder)
    );
    assert_eq!(object.body.as_ref().unwrap().angular_velocity, Vec3::Y);
    assert_eq!(
        object.collider.as_ref().unwrap().custom_physical_properties,
        Some(physical)
    );
    assert!(
        restored
            .world_pose(id)
            .unwrap()
            .rotation
            .dot(world.world_pose(id).unwrap().rotation)
            .abs()
            > 0.999_999
    );
}

#[test]
fn rotated_block_rejects_empty_bound_corners() {
    let rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
    let part = collider(
        1,
        Vec3::ZERO,
        rotation,
        Vec3::new(8.0, 2.0, 1.0),
        Shape::Block,
    );

    let empty_corner = Aabb::from_center_size(Vec3::new(3.0, 0.0, 3.0), Vec3::splat(0.2));
    assert!(part.bounds.overlaps(&empty_corner));
    assert!(!part.overlaps_aabb(&empty_corner));
    assert!(part.overlaps_aabb(&Aabb::from_center_size(Vec3::ZERO, Vec3::splat(0.2))));
}

#[test]
fn batched_rays_match_exact() {
    let part = collider(
        41,
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::splat(2.0),
        Shape::Block,
    );
    let hits = part.cast_rays(
        &[
            (Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 7.0)),
            (Vec3::new(5.0, 0.0, 0.0), Vec3::X),
            (Vec3::ZERO, Vec3::ZERO),
        ],
        10.0,
    );

    let hit = hits[0].expect("front ray should hit the block");
    assert_eq!(hit.object, Some(41));
    assert!((hit.distance - 4.0).abs() < 1e-4);
    assert!((hit.position - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-4);
    assert!((hit.normal + Vec3::Z).length() < 1e-4);
    assert!(hits[1].is_none());
    assert!(hits[2].is_none());
}

#[test]
fn wedge_query_rejects_space_above_slope() {
    let wedge = collider(
        1,
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::splat(2.0),
        Shape::Wedge,
    );
    let above_slope = Aabb::from_center_size(Vec3::new(0.0, 0.8, -0.8), Vec3::splat(0.1));
    let below_slope = Aabb::from_center_size(Vec3::new(0.0, -0.8, -0.8), Vec3::splat(0.1));
    assert!(wedge.bounds.overlaps(&above_slope));
    assert!(!wedge.overlaps_aabb(&above_slope));
    assert!(wedge.overlaps_aabb(&below_slope));
}

#[test]
fn ball_overlap_ignores_bounding_box_corners() {
    let ball = collider(1, Vec3::ZERO, Quat::IDENTITY, Vec3::splat(4.0), Shape::Ball);
    let empty_corner = Aabb::from_center_size(Vec3::new(1.9, 1.9, 0.0), Vec3::splat(0.05));
    assert!(ball.bounds.overlaps(&empty_corner));
    assert!(!ball.overlaps_aabb(&empty_corner));
    assert!(ball.overlaps_aabb(&Aabb::from_center_size(
        Vec3::new(1.9, 0.0, 0.0),
        Vec3::splat(0.3)
    )));
}

#[test]
fn serialized_place_rebuilds_membership() {
    let mut edit = World::new_with_context(RuntimeContext::Studio);
    let part = edit.spawn(Object::block().anchored().at(Vec3::new(7.0, 8.0, 9.0)));

    let bytes = serialize::save_astx(edit.instances()).unwrap();
    let arena = serialize::load_astx(&bytes).unwrap();
    let play = World::from_instance_arena(RuntimeContext::Studio, arena).unwrap();
    let loaded = play
        .world_object(part)
        .expect("authored Object survives play clone");
    assert!(loaded.in_world);
    assert_eq!(
        play.world_pose(part).unwrap().position,
        Vec3::new(7.0, 8.0, 9.0)
    );
    assert_eq!(play.data_model.context(), RuntimeContext::Studio);
}

#[test]
fn box_penetration_returns_shortest_exit() {
    let block = collider(
        1,
        Vec3::new(0.0, 0.0, 0.0),
        Quat::IDENTITY,
        Vec3::new(10.0, 10.0, 10.0),
        Shape::Block,
    );
    let half = Vec3::new(1.0, 2.5, 0.5);
    let center = Vec3::new(5.0 + half.x - 1.0, 0.0, 0.0);
    let push = block
        .penetration_of_box(center, half, Quat::IDENTITY)
        .expect("an overlapping box is penetrating");
    assert!(
        push.x > 0.9 && push.x < 1.1 && Vec3::new(0.0, push.y, push.z).length() < 0.05,
        "expected about one metre along +X, got {push:?}"
    );
    assert!(
        block
            .penetration_of_box(center + push, half, Quat::IDENTITY)
            .is_none_or(|residue| residue.length() < 1.0e-3),
        "the push should separate the box"
    );

    assert!(
        block
            .penetration_of_box(Vec3::new(20.0, 0.0, 0.0), half, Quat::IDENTITY)
            .is_none()
    );

    let turned = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let center = Vec3::new(0.0, 0.0, 5.0 + half.x - 1.0);
    let push = turned_push(&block, center, half, turned);
    assert!(
        push.z > 0.9 && push.z < 1.1,
        "a turned box still leaves along the face it is through, got {push:?}"
    );
}

fn turned_push(block: &PrimitiveCollider, center: Vec3, half: Vec3, rotation: Quat) -> Vec3 {
    block
        .penetration_of_box(center, half, rotation)
        .expect("an overlapping turned box is penetrating")
}

#[test]
fn rotated_box_sweep_reports_world_normal() {
    let wall = collider(
        1,
        Vec3::new(0.0, 0.0, 10.0),
        Quat::IDENTITY,
        Vec3::new(40.0, 20.0, 2.0),
        Shape::Block,
    );
    let half = Vec3::new(1.0, 2.5, 0.5);
    let hit = wall
        .cast_box(
            Vec3::ZERO,
            half,
            Quat::from_rotation_y(0.3),
            Vec3::new(0.0, 0.0, 12.0),
        )
        .expect("the sweep reaches the wall");
    assert!(
        hit.normal.z < -0.9,
        "the wall's own outward normal is -Z, got {:?}",
        hit.normal
    );
}

#[test]
fn serialized_place_bindable_events() {
    let mut edit = World::new_with_context(RuntimeContext::Studio);
    let part = edit.spawn(Object::block().anchored());
    let event = edit.create_instance(ClassId::BindableEvent).unwrap();
    assert!(edit.set_instance_parent(event, Some(part)));

    let bytes = serialize::save_astx(edit.instances()).unwrap();
    let arena = serialize::load_astx(&bytes).unwrap();
    let play = World::from_instance_arena(RuntimeContext::Studio, arena).unwrap();
    let node = play
        .node(event)
        .expect("the BindableEvent survives the round trip");
    assert_eq!(node.class, ClassId::BindableEvent);
    assert_eq!(
        play.node(part).map(|node| node.class),
        Some(ClassId::Object)
    );
}
