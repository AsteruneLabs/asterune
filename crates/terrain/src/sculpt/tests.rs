use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::shapes::Shape;
use asterune_core_types::terrain::tiles::{BRICK_LEVELS, BRICK_SAMPLES, BRICK_SIDE, KEEP_MATERIAL};
use glam::Quat;

use super::*;
use crate::compose::compose;
use crate::compose::tests::{everything, ground, slope};
use crate::edit::layer_for;
use crate::query::surface_height;

fn height(field: &TerrainField, x: f32, z: f32) -> f32 {
    surface_height(field, x, z, 100.0, -100.0).expect("ground")
}

fn brush(center: Vec3, radius: f32) -> Brush {
    Brush {
        center,
        radius,
        strength: 1.0,
        falloff: 0.5,
        auto_material: true,
        ..Brush::default()
    }
}

fn bricks(field: &TerrainField) -> usize {
    field
        .keys()
        .filter(|key| matches!(key, TileKey::Brick { .. }))
        .count()
}

#[test]
fn growing_open_ground_writes_only_offsets() {
    let mut field = ground(1, |_, _| 5.0);
    let at = Vec3::new(0.0, 5.0, 0.0);
    for _ in 0..4 {
        sculpt(&mut field, SculptOp::Grow, &brush(at, 6.0));
    }
    assert_eq!(bricks(&field), 0);
    let middle = height(&field, 0.0, 0.0);
    assert!((middle - (5.0 + 4.0 * 6.0 * 0.06)).abs() < 0.02, "{middle}");
    assert_eq!(height(&field, 7.0, 0.0), 5.0);
    let around =
        [(2.5, 2.5), (-2.5, 2.5), (2.5, -2.5), (-2.5, -2.5)].map(|(x, z)| height(&field, x, z));
    assert!(
        around.iter().all(|h| (h - around[0]).abs() < 0.01),
        "{around:?}"
    );
}

#[test]
fn smoothing_reduces_roughness_and_preserves_level() {
    let rough = |x: f32, _: f32| (x * std::f32::consts::TAU / 3.0).cos();
    let mut field = ground(1, rough);
    let spread = |field: &TerrainField| {
        let heights: Vec<f32> = (-12..=12)
            .map(|x| height(field, x as f32 * 0.5, 0.0))
            .collect();
        let mean = heights.iter().sum::<f32>() / heights.len() as f32;
        let most = heights.iter().map(|h| (h - mean).abs()).fold(0.0, f32::max);
        (mean, most)
    };
    let (_, before) = spread(&field);
    for _ in 0..12 {
        sculpt(&mut field, SculptOp::Smooth, &brush(Vec3::ZERO, 25.0));
    }
    let (mean, after) = spread(&field);
    assert!(after < before * 0.35, "{before} to {after}");
    assert!(mean.abs() < 0.15, "{mean}");
}

#[test]
fn flatten_mode_limits_displacement_toward_plane() {
    let slope = |x: f32, _: f32| x * 0.3;
    let flat = |mode| SculptOp::Flatten {
        point: Vec3::new(0.0, 1.0, 0.0),
        normal: Vec3::Y,
        mode,
    };
    for (mode, low, high) in [
        (FlattenMode::Both, 1.0, 1.0),
        (FlattenMode::Erode, -0.6, 1.0),
        (FlattenMode::Grow, 1.0, 1.8),
    ] {
        let mut field = ground(1, slope);
        let brush = Brush {
            falloff: 0.0,
            ..brush(Vec3::ZERO, 12.0)
        };
        sculpt(&mut field, flat(mode), &brush);
        assert!((height(&field, -2.0, 0.0) - low).abs() < 0.02, "{mode:?}");
        assert!((height(&field, 6.0, 0.0) - high).abs() < 0.02, "{mode:?}");
    }
}

#[test]
fn painting_changes_material_and_not_shape() {
    let mut field = ground(1, |x, _| x * 0.1);
    let paint = Brush {
        falloff: 0.0,
        material: TerrainMaterial::SNOW,
        ..brush(Vec3::ZERO, 5.0)
    };
    sculpt(&mut field, SculptOp::Paint, &paint);
    let at = |field: &TerrainField, x: f32| {
        let point = Vec3::new(x, x * 0.1, 0.0);
        Materials::new(field, point, point)
            .at(point, 0.0)
            .material()
    };
    assert_eq!(at(&field, 3.0), TerrainMaterial::SNOW.index());
    assert_ne!(at(&field, 8.0), TerrainMaterial::SNOW.index());
    assert!((height(&field, 3.0, 0.0) - 0.3).abs() < 1e-3);
    let sand = Brush {
        material: TerrainMaterial::SAND,
        ..Brush {
            radius: 30.0,
            ..paint
        }
    };
    let from = TerrainMaterial::SNOW;
    sculpt(&mut field, SculptOp::Replace { from }, &sand);
    assert_eq!(at(&field, 3.0), TerrainMaterial::SAND.index());
    assert_ne!(at(&field, 8.0), TerrainMaterial::SAND.index());
}

#[test]
fn additive_brush_creates_overhang() {
    let mut field = ground(1, |_, _| 0.0);
    let mut add = brush(Vec3::new(0.0, 6.0, 0.0), 3.0);
    add.falloff = 0.0;
    add.auto_material = false;
    add.material = TerrainMaterial::ROCK;
    sculpt(&mut field, SculptOp::Add, &add);
    assert!(bricks(&field) > 0);
    assert!((height(&field, 0.0, 0.0) - 9.0).abs() < 0.05);
    let under = surface_height(&field, 0.0, 0.0, 2.0, -5.0).unwrap();
    assert!(under.abs() < 0.02, "the ground under it stays: {under}");
    sculpt(
        &mut field,
        SculptOp::Subtract,
        &Brush { radius: 4.5, ..add },
    );
    assert!(height(&field, 0.0, 0.0).abs() < 0.02, "gone again");
}

#[test]
fn brush_in_cave_shapes_walls() {
    let mut field = ground(1, |_, _| 20.0);
    let cave = Vec3::new(0.0, 5.0, 0.0);
    let hollow = Brush {
        falloff: 0.0,
        ..brush(cave, 5.0)
    };
    sculpt(&mut field, SculptOp::Subtract, &hollow);
    let floor = |field: &TerrainField| surface_height(field, 0.0, 0.0, 5.0, -10.0).unwrap();
    let before = floor(&field);
    assert!(before.abs() < 0.05, "{before}");
    let at_floor = brush(Vec3::ZERO, 3.0);
    for _ in 0..5 {
        sculpt(&mut field, SculptOp::Erode, &at_floor);
    }
    let dug = before - floor(&field);
    assert!((dug - 5.0 * 0.18).abs() < 0.12, "{dug}");
    assert_eq!(height(&field, 0.0, 0.0), 20.0, "the ground over it");
    assert!(field.offset_tile(0, 0).is_none());
}

#[test]
fn zero_weight_brush_preserves_terrain() {
    let mut field = ground(1, |_, _| 0.0);
    let revision = field.revision();
    for (center, radius, strength) in [
        (Vec3::NAN, 3.0, 1.0),
        (Vec3::ZERO, 0.0, 1.0),
        (Vec3::ZERO, 3.0, 0.0),
        (Vec3::new(0.0, 50.0, 0.0), 3.0, 1.0),
    ] {
        let brush = Brush {
            strength,
            ..brush(center, radius)
        };
        assert_eq!(sculpt(&mut field, SculptOp::Grow, &brush).tiles, 0);
    }
    assert_eq!(field.revision(), revision);
}

#[test]
fn growth_uses_brush_material_unless_automatic() {
    for (automatic, expected) in [(true, KEEP_MATERIAL), (false, TerrainMaterial::MUD.index())] {
        let mut field = ground(1, |_, _| 0.0);
        let grow = Brush {
            material: TerrainMaterial::MUD,
            auto_material: automatic,
            ..brush(Vec3::new(8.0, 0.0, 8.0), 4.0)
        };
        sculpt(&mut field, SculptOp::Grow, &grow);
        let tile = field.offset_tile(0, 0).unwrap();
        assert_eq!(tile.get((16 * TILE_SIDE + 16) as usize).paint, expected);
    }
}

fn ball(radius: f32) -> TerrainField {
    let mut field = TerrainField::new();
    let shape = Shape::Ball {
        center: Vec3::ZERO,
        radius,
    };
    crate::edit::fill(&mut field, &shape, Some(TerrainMaterial::ROCK));
    field
}

#[test]
fn grow_moves_brick_surface_by_rate() {
    let mut field = ball(2.0);
    let wide = Brush {
        falloff: 0.0,
        ..brush(Vec3::ZERO, 10.0)
    };
    for _ in 0..5 {
        sculpt(&mut field, SculptOp::Grow, &wide);
    }
    let top = height(&field, 0.0, 0.0);
    assert!((top - 5.0).abs() < 0.3, "{top}");
}

#[test]
fn erode_leaves_deep_ground_solid() {
    let mut field = ball(9.0);
    let wide = Brush {
        falloff: 0.0,
        ..brush(Vec3::ZERO, 12.0)
    };
    for _ in 0..5 {
        sculpt(&mut field, SculptOp::Erode, &wide);
    }
    let top = height(&field, 0.0, 0.0);
    assert!((top - 6.0).abs() < 0.3, "{top}");
    assert!(crate::compose::distance_at(&field, Vec3::ZERO) < 0.0);
}

#[test]
fn sculpt_ignores_unsound_options() {
    let before = {
        let mut field = ground(1, |_, _| 5.0);
        sculpt(
            &mut field,
            SculptOp::Grow,
            &brush(Vec3::new(0.0, 5.0, 0.0), 6.0),
        );
        field
    };
    let at = Vec3::new(0.0, 5.0, 0.0);
    let flatten = SculptOp::Flatten {
        point: Vec3::splat(f32::NAN),
        normal: Vec3::Y,
        mode: FlattenMode::Both,
    };
    let plain = brush(at, 6.0);
    for (op, brush) in [
        (
            SculptOp::Grow,
            Brush {
                strength: f32::NAN,
                ..plain
            },
        ),
        (
            SculptOp::Grow,
            Brush {
                falloff: f32::NAN,
                ..plain
            },
        ),
        (flatten, plain),
    ] {
        let mut field = before.clone();
        sculpt(&mut field, op, &brush);
        assert_eq!(field.differing_tiles(&before), [], "{op:?} {brush:?}");
    }
}

#[test]
fn additive_brush_fills_clipped_rotated_corner() {
    let radius = 40.0;
    let tip = radius * std::f32::consts::SQRT_2;
    let mut field = TerrainField::new();
    let cube = Brush {
        shape: BrushShape::Cube,
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
        within: Some((Vec3::new(30.0, -5.0, -60.0), Vec3::splat(60.0))),
        ..brush(Vec3::ZERO, radius)
    };
    sculpt(&mut field, SculptOp::Add, &cube);
    let solid = |x: f32| {
        let at = (Vec3::new(x, 0.0, 0.0) / QUARTER).as_ivec3();
        compose(&field, at, IVec3::ONE, 1).get(IVec3::ZERO) < 0.0
    };
    assert!(solid(tip - 2.0) && solid(32.0));
    assert!(!solid(tip + 1.5) && !solid(26.0) && !solid(0.0));
}

#[test]
fn add_and_dig_adjust_samples_toward_sphere() {
    let places = [
        (everything(), 5.0, 0.5),
        (everything(), 14.0, 1.0),
        (everything(), 44.0, 0.5),
        (slope(1.6, TerrainMaterial::ROCK), 40.0, 0.5),
    ];
    for (mut field, radius, strength) in places {
        let level = level_for(radius * 2.0);
        let (cell, band) = (BRICK_CELLS[level], BRICK_BANDS[level]);
        let stride = (cell * 4.0) as i32 * 3;
        let half = ((radius + band * 2.0) / (cell * 3.0)) as i32;
        let center = Vec3::new(3.3, 2.1, -4.7);
        let middle = (center / (cell * 3.0)).round().as_ivec3();
        let samples = |field: &TerrainField| {
            let origin = (middle - half) * stride;
            compose(field, origin, IVec3::splat(half * 2 + 1), stride)
        };
        for (step, op) in [
            SculptOp::Add,
            SculptOp::Add,
            SculptOp::Subtract,
            SculptOp::Add,
        ]
        .into_iter()
        .enumerate()
        {
            let brush = Brush {
                strength,
                auto_material: false,
                material: TerrainMaterial::SAND,
                within: (step == 1).then(|| (Vec3::splat(-9.0), Vec3::splat(20.0))),
                ..brush(center, radius)
            };
            let before = samples(&field);
            sculpt(&mut field, op, &brush);
            let after = samples(&field);
            let layer = layer_for(&field, center - radius, center + radius);
            for index in 0..before.distance.len() as i32 {
                let side = before.size.x;
                let at = IVec3::new(index % side, index / (side * side), index / side % side);
                let point = before.position(at);
                let now = before.get(at);
                let bricks = field.bricks_in(point, point).into_iter();
                let finest = bricks.filter(|(of, ..)| *of == layer).map(|(_, at, ..)| at);
                let least = BRICK_BANDS[finest.fold(level, usize::min)];
                let told = |distance: f32, band: f32| distance.clamp(-band, band);
                let ball = match brush.within {
                    Some((low, high)) if point.clamp(low, high) != point => f32::INFINITY,
                    _ => point.distance(center) - radius,
                };
                let goal = match op {
                    SculptOp::Add => now.min(ball),
                    _ => now.max(-ball),
                };
                let toward = told(now, band) + (told(goal, band) - told(now, band)) * strength;
                let (shaped, expected) = (told(after.get(at), least), told(toward, least));
                assert!(
                    (shaped - expected).abs() <= 1.0 / 256.0,
                    "{op:?} r{radius} at {point}: {now} became {shaped}, not {expected}"
                );
            }
        }
    }
}

#[test]
fn additive_material_extends_one_cell_beyond_sphere() {
    let mut field = everything();
    let (center, radius) = (Vec3::new(3.3, 2.1, -4.7), 44.0);
    let brush = Brush {
        auto_material: false,
        material: TerrainMaterial::SAND,
        ..brush(center, radius)
    };
    sculpt(&mut field, SculptOp::Add, &brush);
    let coarsest = BRICK_CELLS[level_for(radius * 2.0)];
    let mut inside = 0;
    let (low, high) = (center - radius, center + radius);
    let layer = layer_for(&field, low, high);
    let mut levels = [0; BRICK_LEVELS];
    for (of, level, at, brick) in field.bricks_in(low, high) {
        if of != layer {
            continue;
        }
        levels[level] += 1;
        let cell = BRICK_CELLS[level];
        for index in 0..BRICK_SAMPLES as i32 {
            let local = IVec3::new(index % 16, index / 256, index / 16 % 16);
            let point = (at * BRICK_SIDE + local).as_vec3() * cell;
            let past = point.distance(center) - radius;
            let laid = brick.material[index as usize] == TerrainMaterial::SAND.index();
            if past < -coarsest {
                assert!(laid, "{point} in a brick of level {level}");
                inside += i32::from(cell == coarsest);
            } else if past > cell {
                assert!(!laid, "{point}, {past} m past it, at level {level}");
            }
        }
    }
    assert!(levels.iter().all(|bricks| *bricks > 0), "{levels:?}");
    let volume = 4.0 / 3.0 * std::f32::consts::PI * (radius - coarsest).powi(3);
    assert!(inside as f32 > volume * 0.99, "{inside} of {volume}");
}
