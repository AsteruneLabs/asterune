use asterune_core_types::terrain::features::{Feature, RibbonMode};
use glam::Quat;

use super::*;
use crate::compose::distance_at;
use crate::compose::tests::{ground, ribbon};
use crate::query::surface_height;

const ROCK: TerrainMaterial = TerrainMaterial::ROCK;

fn ball(center: Vec3, radius: f32) -> Shape {
    Shape::Ball { center, radius }
}

fn material(field: &TerrainField, point: Vec3) -> TerrainMaterial {
    crate::query::sample(field, point).material
}

#[test]
fn filled_ball_matches_sphere_distance() {
    let mut field = TerrainField::new();
    let center = Vec3::new(3.3, 40.0, -7.1);
    let edited = fill(&mut field, &ball(center, 4.0), Some(ROCK));
    assert!(edited.tiles > 0);
    for direction in [Vec3::X, Vec3::NEG_Y, Vec3::new(0.6, 0.0, 0.8)] {
        for away in [3.5, 4.0, 4.5] {
            let distance = distance_at(&field, center + direction * away);
            assert!((distance - (away - 4.0)).abs() < 0.03, "{distance}");
        }
    }
    assert!(distance_at(&field, center) < 0.0, "solid through");
    assert_eq!(material(&field, center + Vec3::Y * 4.0), ROCK);
    fill(&mut field, &ball(center, 7.0), None);
    assert!(distance_at(&field, center) > 0.0, "and taken away again");
}

#[test]
fn large_fill_scales_with_surface_area() {
    let mut field = TerrainField::new();
    let slab = Shape::Block {
        position: Vec3::new(0.0, -300.0, 0.0),
        rotation: Quat::IDENTITY,
        size: Vec3::new(320.0, 600.0, 320.0),
    };
    fill(&mut field, &slab, Some(ROCK));
    let top = surface_height(&field, 10.5, 3.25, 50.0, -50.0).unwrap();
    assert!(top.abs() < 0.01, "{top}");
    assert!(field.bytes() < 973_000 * 3 * 32, "{}", field.bytes());
}

#[test]
fn edit_accounts_for_unmodified_ground_depth() {
    let mut field = ground(1, |_, _| 20.0);
    reshape(
        &mut field,
        &Reshape {
            min: Vec3::new(-20.0, -20.0, -20.0),
            max: Vec3::new(20.0, 20.0, 20.0),
            level: 2,
            margin: 0.0,
            touches: &|_, _| Touch::Some,
            solid: None,
            idle: Idle::NONE,
            distance: |here: &Here| {
                if here.distance < -12.5 {
                    4.0
                } else {
                    here.distance
                }
            },
            material: |here: &Here, _| here.laid,
        },
    );
    assert!(distance_at(&field, Vec3::new(1.0, 8.0, 1.0)) < 0.0);
    assert!(distance_at(&field, Vec3::new(1.0, 7.0, 1.0)) > 0.0);
}

#[test]
fn digging_preserves_landscape_tiles() {
    let mut field = ground(1, |_, _| 10.0);
    let heights = field.tile(&TileKey::Height { z: 0, x: 0 }).unwrap();
    fill(&mut field, &ball(Vec3::new(8.0, 10.0, 8.0), 3.0), None);
    let bottom = surface_height(&field, 8.0, 8.0, 60.0, -60.0).unwrap();
    assert!((bottom - 7.0).abs() < 0.03, "{bottom}");
    let beside = surface_height(&field, 12.0, 8.0, 60.0, -60.0).unwrap();
    assert!((beside - 10.0).abs() < 0.01, "{beside}");
    let after = field.tile(&TileKey::Height { z: 0, x: 0 }).unwrap();
    assert!(heights.shares(&after));
}

#[test]
fn coarse_edit_updates_finer_bricks() {
    let mut field = ground(1, |_, _| 0.0);
    fill(&mut field, &ball(Vec3::new(2.0, 1.0, 2.0), 1.5), Some(ROCK));
    let fine = |field: &TerrainField| {
        field
            .keys()
            .filter(|key| matches!(key, TileKey::Brick { level: 0, .. }))
            .count()
    };
    assert!(fine(&field) > 0);
    fill(&mut field, &ball(Vec3::new(2.0, 0.0, 2.0), 20.0), None);
    for y in [0.0, 1.0, 2.0] {
        let distance = distance_at(&field, Vec3::new(2.0, y, 2.0));
        assert!(distance > 0.9, "a speck is left at {y}: {distance}");
    }
}

#[test]
fn terrain_edit_overrides_road() {
    let mut field = ground(1, |_, _| 0.0);
    let road = ribbon(
        RibbonMode::Flatten,
        &[Vec3::new(-40.0, 5.0, 0.0), Vec3::new(40.0, 5.0, 0.0)],
        6.0,
        0.0,
    );
    field.set_features(vec![Feature::new(1, road)]);
    fill(&mut field, &ball(Vec3::new(0.0, 5.0, 0.0), 2.0), None);
    let hole = surface_height(&field, 0.0, 0.0, 30.0, -30.0).unwrap();
    assert!((hole - 3.0).abs() < 0.05, "{hole}");
    fill(&mut field, &ball(Vec3::new(0.0, 0.0, 50.0), 2.0), None);
    let layers: Vec<(Layer, bool)> = field
        .keys()
        .filter_map(|key| match key {
            TileKey::Brick { layer, z, .. } => Some((layer, z > 4)),
            _ => None,
        })
        .collect();
    assert!(layers.contains(&(Layer::Over, false)));
    assert!(layers.contains(&(Layer::Under, true)));
    assert!(!layers.contains(&(Layer::Over, true)));
}

#[test]
fn edit_reports_modified_bounds() {
    let mut field = ground(1, |_, _| 0.0);
    let (generation, revision) = (field.generation(), field.revision());
    let edited = fill(&mut field, &ball(Vec3::new(5.0, 0.0, 5.0), 2.0), None);
    let (min, max) = edited.area.unwrap();
    assert!(min.x <= 3.0 && max.x >= 7.0, "{min} {max}");
    assert!(min.x >= 1.0 && max.x <= 9.0, "{min} {max}");
    let changes = field.changes_since(generation, revision);
    assert_eq!(changes.edits.len(), edited.tiles);
    assert!(changes.edits.iter().all(|e| e.min.cmpge(min).all()));
}

#[test]
fn terrain_copy_preserves_shape_after_translation() {
    let mut field = ground(1, |_, _| 0.0);
    let post = Shape::Block {
        position: Vec3::new(4.0, 1.0, 2.0),
        rotation: Quat::IDENTITY,
        size: Vec3::new(4.0, 4.0, 2.0),
    };
    fill(&mut field, &post, Some(ROCK));
    let region = copy(&field, Vec3::new(0.0, 0.5, 0.0), Vec3::new(8.0, 5.0, 8.0));
    assert!(!region.is_empty());
    let by = Vec3::new(-40.0, 0.0, 20.0);
    paste(&mut field, &region, Vec3::new(0.0, 0.5, 0.0) + by, false);
    let top = Vec3::new(4.0, 3.0, 2.0);
    assert!((distance_at(&field, top + by)).abs() < 0.05);
    assert_eq!(material(&field, top + by), ROCK);
    let beside = surface_height(&field, 1.0 + by.x, 6.0 + by.z, 20.0, -5.0).unwrap();
    assert!(beside.abs() < 0.05, "open parts leave the ground: {beside}");
}

#[test]
fn terrain_copy_inherits_object_rotation() {
    let mut field = TerrainField::new();
    fill(&mut field, &ball(Vec3::new(6.0, 2.0, 1.0), 1.0), Some(ROCK));
    let region = copy(&field, Vec3::ZERO, Vec3::new(8.0, 4.0, 4.0));
    let turned = region.rotated(1);
    assert_eq!(turned.span(), Vec3::new(4.0, 4.0, 8.0));
    let mut other = TerrainField::new();
    paste(&mut other, &turned, Vec3::ZERO, false);
    assert!(distance_at(&other, Vec3::new(1.0, 2.0, 2.0)) < -0.5);
    assert_eq!(turned.rotated(3), region);
    assert_eq!(region.mirrored(2).mirrored(2), region);
    assert!(region.mirrored(0).distance[region.index(IVec3::new(8, 8, 4))] < 0.0);
}

#[test]
fn material_replacement_respects_box_bounds() {
    let mut field = ground(2, |x, _| if x < 0.0 { 0.0 } else { 30.0 });
    let grass = material(&field, Vec3::new(-20.0, 0.0, 0.0));
    let ball = |x: f32| Shape::Ball {
        center: Vec3::new(x, 0.0, 0.0),
        radius: 3.0,
    };
    fill(&mut field, &ball(-20.0), Some(ROCK));
    fill(&mut field, &ball(-50.0), Some(ROCK));
    let sand = TerrainMaterial::SAND;
    let (min, max) = (Vec3::new(-40.0, -10.0, -40.0), Vec3::new(40.0, 10.0, 40.0));
    let top = |x: f32, y: f32| Vec3::new(x, y, 0.0);
    assert!(replace_material(&mut field, min, max, ROCK, sand).tiles > 0);
    assert_eq!(material(&field, top(-20.0, 3.0)), sand);
    assert_eq!(material(&field, top(-50.0, 3.0)), ROCK, "outside the box");
    replace_material(&mut field, min, max, grass, sand);
    assert_eq!(material(&field, top(-10.0, 0.0)), sand);
    assert_eq!(material(&field, top(20.0, 30.0)), grass, "over the box");
}

#[test]
fn oversized_clear_removes_all_terrain() {
    let mut field = ground(1, |x, _| x * 0.1);
    fill(
        &mut field,
        &Shape::Ball {
            center: Vec3::new(0.0, 40.0, 0.0),
            radius: 4.0,
        },
        Some(ROCK),
    );
    let everything = Shape::Block {
        position: Vec3::ZERO,
        rotation: glam::Quat::IDENTITY,
        size: Vec3::splat(4000.0),
    };
    fill(&mut field, &everything, None);
    for x in [-30.0, 0.0, 25.0] {
        assert_eq!(
            crate::query::surface_height(&field, x, 0.0, 500.0, -500.0),
            None
        );
    }
}
