use asterune_core_types::terrain::features::{Feature, Stamp, StampMode};
use asterune_core_types::terrain::picture::Picture;
use asterune_core_types::terrain::shapes::Shape;
use glam::Quat;

use super::*;
use crate::compose::tests::ground;
use crate::edit::fill;

#[test]
fn downward_ray_hits_surface() {
    let field = ground(2, |x, z| (x * 0.1).sin() * 3.0 + z * 0.2);
    for (x, z) in [(0.0, 0.0), (17.3, -9.8), (-60.1, 44.4)] {
        let height = surface_height(&field, x, z, 100.0, -100.0).unwrap();
        let hit = raycast(&field, Vec3::new(x, 90.0, z), Vec3::NEG_Y, 200.0).unwrap();
        assert!(
            (hit.point.y - height).abs() < 0.01,
            "{} {height}",
            hit.point.y
        );
        assert!((hit.distance - (90.0 - height)).abs() < 0.01);
        assert!(hit.normal.y > 0.8);
    }
    let height = surface_height(&field, 0.0, 10.0, 100.0, -100.0).unwrap();
    assert!((height - 2.0).abs() < 0.01, "{height}");
}

#[test]
fn extents_and_overview_reach_top_of_stamp() {
    let mut field = ground(2, |_, _| 5.0);
    field.set_features(vec![Feature::new(
        1,
        FeatureKind::Stamp(Stamp {
            mode: StampMode::Add,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            size: Vec3::new(20.0, 40.0, 20.0),
            picture: Picture::new(2, 2, vec![1.0; 4]),
            falloff: 0.0,
            bare_from: 0.0,
        }),
    )]);
    let (_, top) = extents(&field).unwrap();
    assert!((45.0..48.0).contains(&top.y), "{top}");
    let seen = overview(&field, Vec2::splat(-30.0), 30.0, 3, 3);
    let heights: Vec<_> = seen
        .iter()
        .map(|place| place.map(|(at, _)| at.round()))
        .collect();
    let mut wanted = [Some(5.0); 9];
    wanted[4] = Some(45.0);
    assert_eq!(heights, wanted);
}

#[test]
fn long_low_ray_hits_near_side_of_hill() {
    let field = ground(8, |x, _| if x > 300.0 { 40.0 } else { 0.0 });
    let origin = Vec3::new(-480.0, 12.0, 5.0);
    let hit = raycast(&field, origin, Vec3::X * 7.0, 2000.0).unwrap();
    assert!((hit.point.x - 300.3).abs() < 0.5, "{}", hit.point);
    assert!(hit.normal.x < -0.9);
    assert!(
        raycast(&field, origin, Vec3::X, 700.0).is_none(),
        "too short"
    );
    assert!(raycast(&field, origin, Vec3::Y, 2000.0).is_none());
    assert!(raycast(&field, origin, Vec3::ZERO, 2000.0).is_none());
}

#[test]
fn ray_hits_isolated_sphere() {
    let mut field = TerrainField::new();
    let center = Vec3::new(700.0, 30.0, -200.0);
    let shape = Shape::Ball {
        center,
        radius: 1.5,
    };
    fill(&mut field, &shape, Some(TerrainMaterial::SLATE));
    let origin = Vec3::new(0.0, 100.0, 0.0);
    let hit = raycast(&field, origin, center - origin, 5000.0).unwrap();
    assert!((hit.point.distance(center) - 1.5).abs() < 0.05);
    assert_eq!(hit.material, TerrainMaterial::SLATE);
    assert!(hit.normal.dot((hit.point - center).normalize()) > 0.95);
}

#[test]
fn underground_ray_detects_reentry() {
    let mut field = ground(1, |_, _| 10.0);
    let cave = Shape::Ball {
        center: Vec3::ZERO,
        radius: 4.0,
    };
    fill(&mut field, &cave, None);
    let hit = raycast(&field, Vec3::new(-8.0, 0.0, 0.0), Vec3::X, 50.0).unwrap();
    assert!((hit.point.x - 4.0).abs() < 0.05, "{}", hit.point);
}

#[test]
fn surface_height_respects_query_range() {
    let mut field = ground(1, |_, _| 0.0);
    let ball = Shape::Ball {
        center: Vec3::new(4.0, 20.0, 4.0),
        radius: 2.0,
    };
    fill(&mut field, &ball, Some(TerrainMaterial::SLATE));
    let at = |top: f32, bottom: f32| surface_height(&field, 4.0, 4.0, top, bottom);
    assert!((at(50.0, -50.0).unwrap() - 22.0).abs() < 0.03);
    assert!(at(17.0, -50.0).unwrap().abs() < 0.01);
    assert_eq!(at(17.0, 5.0), None);
    assert_eq!(surface_height(&field, 500.0, 0.0, 50.0, -50.0), None);
}

#[test]
fn floor_query_returns_cave_and_overlying_ground() {
    let mut field = ground(1, |_, _| 10.0);
    let cave = Shape::Ball {
        center: Vec3::ZERO,
        radius: 4.0,
    };
    fill(&mut field, &cave, None);
    let heights = |bottom: f32, top: f32| -> Vec<f32> {
        floors(&field, 0.0, 0.0, bottom, top)
            .iter()
            .inspect(|floor| assert!(floor.normal.y > 0.98, "{}", floor.normal))
            .map(|floor| floor.height)
            .collect()
    };
    let all = heights(-20.0, 20.0);
    assert_eq!(all.len(), 2, "{all:?}");
    assert!((all[0] + 4.0).abs() < 0.05 && (all[1] - 10.0).abs() < 0.01);
    assert_eq!(heights(0.0, 20.0).len(), 1);
}

#[test]
fn fill_query_detects_intersecting_ground() {
    let mut field = ground(1, |_, _| 0.0);
    let wall = Shape::Block {
        position: Vec3::new(10.0, 5.0, 0.0),
        size: Vec3::new(2.0, 20.0, 20.0),
        rotation: glam::Quat::IDENTITY,
    };
    fill(&mut field, &wall, Some(TerrainMaterial::ROCK));
    let filled = |x: f32, y: f32| {
        let center = Vec3::new(x, y, 0.0);
        fills(&field, center - 0.4, center + 0.4)
    };
    assert!(!filled(0.0, 0.5), "stands clear of the ground");
    assert!(filled(0.0, 0.3), "sunk into the ground");
    assert!(filled(-20.0, -10.0), "deep in the ground");
    assert!(!filled(8.5, 6.0), "beside the wall");
    assert!(filled(8.8, 6.0), "into the wall");
    let sliver = |x: f32| {
        fills(
            &field,
            Vec3::new(x, 6.0, 0.1),
            Vec3::new(x + 0.02, 6.02, 0.12),
        )
    };
    assert!(sliver(9.6) && !sliver(8.8));
}

#[test]
fn surface_height_interpolates_brick_samples() {
    let mut field = ground(1, |_, _| 0.0);
    let ball = Shape::Ball {
        center: Vec3::new(0.0, 4.0, 0.0),
        radius: 18.0,
    };
    fill(&mut field, &ball, Some(TerrainMaterial::ROCK));
    for step in 0..40 {
        let x = step as f32 * -0.05;
        let height = surface_height(&field, x, 0.0, 100.0, -100.0);
        assert!(
            height.is_some_and(|height| (height - 22.0).abs() < 0.3),
            "{x}: {height:?}"
        );
    }
}

#[test]
fn overview_samples_highest_ground_per_row() {
    let mut field = ground(1, |x, _| if x > 10.0 { 6.0 } else { 1.0 });
    let slab = Shape::Block {
        position: Vec3::new(-20.0, 30.0, 8.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(8.0, 4.0, 8.0),
    };
    fill(&mut field, &slab, Some(TerrainMaterial::SLATE));
    let seen = overview(&field, Vec2::new(-20.0, -8.0), 40.0, 3, 1);
    assert_eq!(seen.len(), 3);
    assert!((seen[0].unwrap().0 - 1.0).abs() < 0.05);
    assert!((seen[1].unwrap().0 - 6.0).abs() < 0.05);
    let below = overview(&field, Vec2::new(-20.0, -8.0), 16.0, 1, 2);
    let (height, material) = below[1].unwrap();
    assert!((height - 32.0).abs() < 0.1, "{height}");
    assert_eq!(material, TerrainMaterial::SLATE);
    assert_eq!(
        overview(&TerrainField::new(), Vec2::ZERO, 1.0, 2, 2),
        [None; 4]
    );
}

#[test]
fn raycast_from_far_away_ends() {
    let field = ground(1, |_, _| 0.0);
    for x in [4.0e4, 1.0e6, 1.0e9, 1.0e30] {
        for direction in [Vec3::X, Vec3::NEG_X, Vec3::new(1e-20, 0.0, 1.0)] {
            assert_eq!(
                raycast(&field, Vec3::new(x, 0.2, 5.0), direction, 90_000.0),
                None
            );
        }
    }
}

#[test]
fn distant_points_return_no_ground() {
    let field = ground(1, |_, _| 0.0);
    for far in [1.0e7, 1.0e12, f32::MAX] {
        for at in [Vec3::splat(far), Vec3::splat(-far), Vec3::X * far] {
            assert!(sample(&field, at + Vec3::Y).distance > 0.0, "{at}");
            assert_eq!(surface_height(&field, at.x, at.z, 10.0, -10.0), None);
            assert!(!fills(&field, at, at + 1.0));
        }
    }
}
