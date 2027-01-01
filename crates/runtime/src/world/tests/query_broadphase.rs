use glam::{EulerRot, Quat, Vec3};
use parry3d::query::{ShapeCastOptions, cast_shapes};

use crate::enums::MATERIAL_WATER;
use crate::instance::object::Shape;
use crate::world::collision::PrimitiveCollider;
use crate::world::model::World;
use crate::world::query::{QueryFilterType, QueryShape, WorldQueryFilter};
use crate::world_api::Object;

struct QueryRng(u64);

impl QueryRng {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32) / ((1u64 << 31) as f32)
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + self.next() * (high - low)
    }
}

fn scattered_world(seed: u64, count: usize) -> World {
    let shapes = [
        Shape::Block,
        Shape::Ball,
        Shape::Cylinder,
        Shape::Wedge,
        Shape::CornerWedge,
        Shape::Prism,
    ];
    let mut rng = QueryRng(seed.wrapping_mul(0x9E3779B97F4A7C15).wrapping_add(11));
    let mut world = World::new();
    for index in 0..count {
        let position = Vec3::new(
            rng.range(-40.0, 40.0),
            rng.range(-6.0, 18.0),
            rng.range(-40.0, 40.0),
        );
        let size = Vec3::new(
            rng.range(0.5, 12.0),
            rng.range(0.5, 12.0),
            rng.range(0.5, 12.0),
        );
        let rotation = Quat::from_euler(
            EulerRot::XYZ,
            rng.range(-3.2, 3.2),
            rng.range(-3.2, 3.2),
            rng.range(-3.2, 3.2),
        );
        world.spawn(
            Object::block()
                .anchored()
                .shape(shapes[index % shapes.len()])
                .size(size)
                .transform(crate::world_api::Transform::new(position, rotation)),
        );
    }
    world
}

fn reference_raycast(
    world: &World,
    origin: Vec3,
    direction: Vec3,
    filter: &WorldQueryFilter,
) -> Option<(u64, f32)> {
    let target = origin + direction;
    let colliders: Vec<PrimitiveCollider> = world
        .physics_scene()
        .colliders()
        .filter(|collider| !(filter.ignore_water && collider.material == MATERIAL_WATER))
        .filter(|collider| collider.can_query)
        .map(|collider| collider.primitive())
        .collect();
    colliders
        .into_iter()
        .filter(|collider| world.query_filter_admits(filter, collider.object.unwrap()))
        .filter_map(|collider| {
            let hit = collider.cast_segment(origin, target)?;
            Some((collider.object.unwrap(), hit.distance))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1).then(left.0.cmp(&right.0)))
}

#[test]
fn raycast_broadphase_matches_full_scan() {
    for seed in 0..24u64 {
        let world = scattered_world(seed, 120);
        let mut rng = QueryRng(seed.wrapping_add(7919));
        let filter = WorldQueryFilter::default();
        let mut hits = 0;
        for _ in 0..160 {
            let origin = Vec3::new(
                rng.range(-60.0, 60.0),
                rng.range(-12.0, 24.0),
                rng.range(-60.0, 60.0),
            );
            let direction = Vec3::new(
                rng.range(-80.0, 80.0),
                rng.range(-30.0, 30.0),
                rng.range(-80.0, 80.0),
            );
            let expected = reference_raycast(&world, origin, direction, &filter);
            let actual = world
                .raycast(origin, direction, &filter)
                .map(|hit| (hit.instance, hit.distance));
            assert_eq!(
                expected.map(|hit| hit.0),
                actual.map(|hit| hit.0),
                "seed {seed} origin {origin:?} direction {direction:?}"
            );
            match (expected, actual) {
                (Some(expected), Some(actual)) => {
                    hits += 1;
                    assert_eq!(expected.1.to_bits(), actual.1.to_bits());
                }
                (None, None) => {}
                _ => unreachable!(),
            }
        }
        assert!(hits > 20, "seed {seed} produced only {hits} hits");
    }
}

#[test]
fn raycast_broadphase_filter() {
    let world = scattered_world(3, 120);
    let ids: Vec<u64> = world.objects().map(|(id, _)| id).collect();
    let origin = Vec3::new(0.0, 4.0, -70.0);
    let direction = Vec3::new(0.0, 0.0, 140.0);
    let unfiltered = world.raycast(origin, direction, &WorldQueryFilter::default());
    let hit = unfiltered.expect("the scattered world blocks the axis");

    let excluded = WorldQueryFilter::ignoring([hit.instance]);
    let after = world.raycast(origin, direction, &excluded);
    assert_ne!(after.map(|hit| hit.instance), Some(hit.instance));
    assert_eq!(
        reference_raycast(&world, origin, direction, &excluded).map(|hit| hit.0),
        after.map(|hit| hit.instance)
    );

    let only = WorldQueryFilter {
        filter_type: QueryFilterType::Include,
        filter_descendants: ids.clone(),
        ..WorldQueryFilter::default()
    };
    assert_eq!(
        world
            .raycast(origin, direction, &only)
            .map(|hit| hit.instance),
        Some(hit.instance)
    );
}

#[test]
fn shapecast_broadphase_matches_full_scan() {
    for seed in 0..12u64 {
        let world = scattered_world(seed, 90);
        let mut rng = QueryRng(seed.wrapping_add(104729));
        let filter = WorldQueryFilter::default();
        let mut hits = 0;
        for index in 0..60 {
            let position = Vec3::new(
                rng.range(-60.0, 60.0),
                rng.range(-10.0, 22.0),
                rng.range(-60.0, 60.0),
            );
            let direction = Vec3::new(
                rng.range(-60.0, 60.0),
                rng.range(-20.0, 20.0),
                rng.range(-60.0, 60.0),
            );
            let shape = if index % 2 == 0 {
                QueryShape::Sphere(rng.range(0.5, 4.0))
            } else {
                QueryShape::Box(Vec3::splat(rng.range(1.0, 5.0)))
            };
            let rotation = Quat::from_euler(
                EulerRot::XYZ,
                rng.range(-3.2, 3.2),
                rng.range(-3.2, 3.2),
                rng.range(-3.2, 3.2),
            );
            let (query, start) = shape.shared_at(position, rotation);
            let velocity = parry3d::na::Vector3::new(direction.x, direction.y, direction.z);
            let travel = direction.length();
            let expected = world
                .objects()
                .map(|(id, _)| id)
                .filter(|id| world.query_filter_admits(&filter, *id))
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|id| {
                    let collider = world.collider_for(id)?;
                    let (target, target_transform) = collider.rapier_shape_and_transform();
                    let hit = cast_shapes(
                        &start,
                        &velocity,
                        query.as_ref(),
                        &target_transform,
                        &parry3d::na::Vector3::zeros(),
                        target.as_ref(),
                        ShapeCastOptions {
                            max_time_of_impact: 1.0,
                            target_distance: 0.0,
                            stop_at_penetration: true,
                            compute_impact_geometry_on_penetration: true,
                        },
                    )
                    .ok()??;
                    Some((id, hit.time_of_impact * travel))
                })
                .min_by(|left, right| left.1.total_cmp(&right.1));
            let actual = world
                .shapecast(shape.clone(), position, rotation, direction, &filter)
                .map(|hit| (hit.instance, hit.distance));
            if expected.map(|h| h.0) != actual.map(|h| h.0) {
                let scene = world.physics_scene();
                for id in [expected.map(|h| h.0), actual.map(|h| h.0)]
                    .into_iter()
                    .flatten()
                {
                    let c = scene.collider(id).unwrap();
                    eprintln!(
                        "DBG {id} {:?} bounds {:?} prim {:?} q{} ",
                        c.primitive().shape,
                        c.bounds,
                        c.primitive().bounds,
                        c.can_query
                    );
                }
                eprintln!("DBG exp {expected:?} act {actual:?}");
            }
            assert_eq!(
                expected.map(|hit| hit.0),
                actual.map(|hit| hit.0),
                "seed {seed} index {index}"
            );
            if let (Some(expected), Some(actual)) = (expected, actual) {
                hits += 1;
                assert_eq!(expected.1.to_bits(), actual.1.to_bits());
            }
        }
        assert!(hits > 5, "seed {seed} produced only {hits} shapecast hits");
    }
}

#[test]
fn incremental_queries_match_full_scan() {
    let mut world = scattered_world(43, 40);
    let ids: Vec<_> = world.objects().map(|(id, _)| id).collect();
    let world_root = world.world_root_id();
    let mut rng = QueryRng(81);
    let filter = WorldQueryFilter::default();
    for step in 0..100 {
        let id = ids[step % ids.len()];
        let position = Vec3::new(
            rng.range(-30.0, 30.0),
            rng.range(-3.0, 6.0),
            rng.range(-30.0, 30.0),
        );
        let size = Vec3::splat(rng.range(1.0, 20.0));
        if world.object(id).unwrap().body.is_some() {
            world
                .set_object_world_frame(
                    id,
                    "Transform",
                    crate::instance::object::Pose::at(position),
                )
                .unwrap();
        } else {
            let mut at = world.world_pose(id).unwrap();
            at.position = position;
            world.set_object_world_frame(id, "Transform", at).unwrap();
        }
        world
            .object_mut(id)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = size;
        let parent = (step % 7 != 0).then_some(world_root);
        world.try_set_instance_parent(id, parent).unwrap();
        let anchored = step % 3 != 0;
        let has_body = world.object(id).unwrap().body.is_some();
        use crate::instance::object::{BuiltinComponent, ComponentKind};
        if anchored && has_body {
            world.remove_builtin(id, ComponentKind::RigidBody).unwrap();
        } else if !anchored && !has_body {
            world
                .add_builtin(id, BuiltinComponent::default_of(ComponentKind::RigidBody))
                .unwrap();
        }
        for _ in 0..10 {
            let origin = Vec3::new(rng.range(-30.0, 30.0), 25.0, rng.range(-30.0, 30.0));
            let direction = Vec3::new(0.0, -50.0, 0.0);
            let expected = reference_raycast(&world, origin, direction, &filter);
            let actual = world
                .raycast(origin, direction, &filter)
                .map(|h| (h.instance, h.distance));
            assert_eq!(actual, expected, "mutation {step}");
        }
    }
}

fn hilly_world() -> World {
    use crate::terrain::landscape::lay_heights;
    let mut world = World::new();
    let side = 513;
    let heights: Vec<f32> = (0..side * side)
        .map(|index| {
            let (x, z) = ((index % side) as f32, (index / side) as f32);
            (x * 0.05).sin() * 6.0 + (z * 0.037).cos() * 9.0
        })
        .collect();
    let field = &mut world.terrain_mut().expect("every place has terrain").field;
    lay_heights(
        field,
        glam::IVec2::ZERO,
        glam::IVec2::splat(side),
        &heights,
        crate::instance::terrain::TerrainMaterial::GRASS,
    );
    world
}

#[test]
fn sphere_sweep_finds_nearest_ground_hit() {
    let world = hilly_world();
    let filter = WorldQueryFilter::default();
    let mut rng = QueryRng(77);
    let mut hits = 0;
    for _ in 0..40 {
        let origin = Vec3::new(rng.range(40.0, 470.0), 20.0, rng.range(40.0, 470.0));
        let direction = Vec3::new(
            rng.range(-120.0, 120.0),
            rng.range(-40.0, 1.0),
            rng.range(-120.0, 120.0),
        );
        let ball = parry3d::shape::Ball::new(0.5);
        let start = parry3d::math::Isometry::translation(origin.x, origin.y, origin.z);
        let velocity = parry3d::na::Vector3::new(direction.x, direction.y, direction.z);
        let around = crate::world::collision::Aabb {
            min: origin.min(origin + direction) - 1.0,
            max: origin.max(origin + direction) + 1.0,
        };
        let expected = world
            .ground()
            .unwrap()
            .colliders_in(&around)
            .iter()
            .filter_map(|collider| {
                let (shape, at) = collider.rapier_shape_and_transform();
                let still = parry3d::na::Vector3::zeros();
                let options = ShapeCastOptions {
                    max_time_of_impact: 1.0,
                    ..ShapeCastOptions::default()
                };
                cast_shapes(
                    &start,
                    &velocity,
                    &ball,
                    &at,
                    &still,
                    shape.as_ref(),
                    options,
                )
                .unwrap()
            })
            .map(|hit| hit.time_of_impact * direction.length())
            .min_by(f32::total_cmp);
        let swept = world.sphere_sweep(origin, 0.5, direction, &filter);
        let cast = world.shapecast(
            QueryShape::Sphere(0.5),
            origin,
            Quat::IDENTITY,
            direction,
            &filter,
        );
        for found in [swept, cast].map(|hit| hit.map(|hit| hit.distance)) {
            assert_eq!(found.is_some(), expected.is_some(), "{origin} {direction}");
            let off = found.unwrap_or(0.0) - expected.unwrap_or(0.0);
            assert!(off.abs() < 1e-3, "{found:?}, not {expected:?}");
        }
        hits += usize::from(expected.is_some());
    }
    assert!((10..40).contains(&hits), "{hits} hits");
}

#[test]
fn sweep_meshes_only_intersecting_ground() {
    let filter = WorldQueryFilter::default();
    let (origin, far) = (Vec3::new(8.0, 200.0, 8.0), Vec3::new(482.0, -192.0, 482.0));
    let meshed = |world: &World| world.ground().unwrap().mesh_count();

    let world = hilly_world();
    assert!(world.sphere_sweep(origin, 0.5, far, &filter).is_none());
    assert!((1..60).contains(&meshed(&world)), "{}", meshed(&world));

    let mut world = hilly_world();
    let wall = Object::block().anchored().size(Vec3::new(1.0, 40.0, 40.0));
    let wall = world.spawn(wall.at(Vec3::new(12.0, 198.0, 8.0)));
    let hit = world.sphere_sweep(origin, 0.5, far, &filter).unwrap();
    assert_eq!(hit.instance, wall);
    assert_eq!(meshed(&world), 0);
}

#[test]
fn oversized_queries_terminate_beyond_terrain() {
    let world = hilly_world();
    let filter = WorldQueryFilter::default();
    let far = Vec3::new(1.0e9, -1.0, 1.0e9);
    let from = Vec3::new(-5.0e8, 60.0, -5.0e8);
    let _ = world.sphere_sweep(from, 0.5, far, &filter);
    let _ = world.raycast(from, far, &filter);
    let vast = crate::world::collision::Aabb {
        min: Vec3::new(-1.0e9, 5000.0, -1.0e9),
        max: Vec3::new(1.0e9, 5001.0, 1.0e9),
    };
    assert!(world.ground().unwrap().colliders_in(&vast).is_empty());
}
