use std::sync::Arc;

use asterune_core_types::terrain::features::{
    Feature, FeatureKind, Ribbon, RibbonMode, RibbonPoint, Stamp, StampMode,
};
use asterune_core_types::terrain::picture::Picture;
use asterune_core_types::terrain::sculpt::{Brush, SculptOp};
use asterune_core_types::terrain::shapes::Shape;
use asterune_core_types::terrain::tiles::{
    BRICK_SIDE, Brick, GroundTraits, HeightSample, HeightTile, KEEP_MATERIAL, OffsetSample,
    OffsetTile, TILE_SAMPLES, TILE_SIDE, Tile, TileKey,
};
use asterune_core_types::terrain::{MaterialRule, TerrainMaterial};
use glam::{IVec2, Quat, Vec2};

use super::features::stamped;
use super::*;
use crate::edit::fill;

const GRASS: u8 = 2;
const DIRT: u8 = 5;

pub(crate) fn ground(tiles: i32, height: impl Fn(f32, f32) -> f32) -> TerrainField {
    let mut field = TerrainField::new();
    for tz in -tiles..tiles {
        for tx in -tiles..tiles {
            let mut tile = HeightTile::empty();
            for index in 0..TILE_SAMPLES as i32 {
                let (x, z) = (index % TILE_SIDE, index / TILE_SIDE);
                tile.set(
                    index as usize,
                    HeightSample {
                        height: height((tx * TILE_SIDE + x) as f32, (tz * TILE_SIDE + z) as f32),
                        surface: GRASS,
                        under: DIRT,
                        traits: GroundTraits::default(),
                    },
                );
            }
            tile.settle();
            field.put(
                TileKey::Height { z: tz, x: tx },
                Some(Tile::Height(Arc::new(tile))),
                None,
            );
        }
    }
    field
}

pub(crate) fn put_brick(
    field: &mut TerrainField,
    layer: Layer,
    level: usize,
    at: IVec3,
    sample: impl Fn(IVec3) -> (f32, u8),
) {
    let mut brick = Brick::empty();
    for index in 0..brick.offset.len() as i32 {
        let local = IVec3::new(
            index % BRICK_SIDE,
            index / (BRICK_SIDE * BRICK_SIDE),
            (index / BRICK_SIDE) % BRICK_SIDE,
        );
        let (offset, material) = sample(local);
        brick.offset[index as usize] = (offset * 256.0) as i16;
        brick.material[index as usize] = material;
    }
    field.put(
        TileKey::brick(layer, level, at),
        Some(Tile::Brick(brick.shared())),
        None,
    );
}

pub(crate) fn ribbon(
    mode: RibbonMode,
    points: &[Vec3],
    half_width: f32,
    depth: f32,
) -> FeatureKind {
    let points = points.iter().map(|position| RibbonPoint {
        position: *position,
        half_width,
        depth,
    });
    FeatureKind::Ribbon(Ribbon::new(mode, points.collect(), 4.0))
}

pub(crate) fn everything() -> TerrainField {
    let mut field = ground(1, |x, z| (x * 0.13).sin() * 4.0 + (z * 0.09).cos() * 6.0);
    let mut tile = OffsetTile::empty();
    for index in 0..TILE_SAMPLES {
        tile.set(
            index,
            OffsetSample {
                offset: ((index * 7919) % 97) as f32 * 0.02 - 1.0,
                paint: KEEP_MATERIAL,
            },
        );
    }
    tile.settle();
    field.put(
        TileKey::Offset { z: 0, x: 0 },
        Some(Tile::Offset(Arc::new(tile))),
        None,
    );
    let rough = |seed: i32| {
        move |at: IVec3| {
            let mixed = (at.x * 73 + at.y * 179 + at.z * 283 + seed) % 41;
            (mixed as f32 * 0.05 - 1.0, KEEP_MATERIAL)
        }
    };
    for (layer, level, at) in [
        (Layer::Under, 2, IVec3::new(0, 0, 0)),
        (Layer::Under, 2, IVec3::new(-1, 0, 0)),
        (Layer::Under, 1, IVec3::new(1, 0, 1)),
        (Layer::Over, 1, IVec3::new(0, 0, 0)),
        (Layer::Under, 0, IVec3::new(2, 1, 1)),
        (Layer::Over, 0, IVec3::new(3, 1, 2)),
    ] {
        put_brick(&mut field, layer, level, at, rough(level as i32 * 11));
    }
    field.set_features(vec![
        Feature::new(
            1,
            ribbon(
                RibbonMode::Flatten,
                &[
                    Vec3::new(-30.0, 2.0, -9.0),
                    Vec3::new(4.0, 5.0, 3.0),
                    Vec3::new(31.0, 1.0, 20.0),
                ],
                3.0,
                0.0,
            ),
        ),
        Feature::new(
            2,
            ribbon(
                RibbonMode::Tunnel,
                &[Vec3::new(-20.0, 0.0, 10.0), Vec3::new(20.0, 3.0, 12.0)],
                2.5,
                0.0,
            ),
        ),
        Feature::new(
            3,
            FeatureKind::Solid {
                shape: Shape::Ball {
                    center: Vec3::new(8.0, 6.0, -6.0),
                    radius: 5.0,
                },
                cut: false,
                blend: 2.0,
            },
        ),
        Feature::new(
            4,
            FeatureKind::Stamp(Stamp {
                mode: StampMode::Add,
                position: Vec3::new(-12.0, 0.0, -12.0),
                rotation: Quat::from_rotation_y(0.7),
                size: Vec3::new(20.0, 6.0, 16.0),
                picture: Picture::new(3, 3, vec![0.0, 0.3, 0.1, 0.5, 1.0, 0.4, 0.2, 0.6, 0.0]),
                falloff: 0.5,
                bare_from: 30.0,
            }),
        ),
    ]);
    field
}

#[test]
fn shared_sample_distance_is_stride_independent() {
    let field = everything();
    let origin = IVec3::new(-64, -32, -64);
    let fine = compose(&field, origin, IVec3::splat(129), 1);
    let mut shared = 0;
    for stride in [2, 4, 8, 16] {
        let coarse = compose(&field, origin, IVec3::splat(128 / stride + 1), stride);
        for y in 0..coarse.size.y {
            for z in 0..coarse.size.z {
                for x in 0..coarse.size.x {
                    let at = IVec3::new(x, y, z);
                    let (a, b) = (fine.get(at * stride), coarse.get(at));
                    assert!(
                        a.to_bits() == b.to_bits(),
                        "stride {stride} at {}: {a} and {b}",
                        coarse.position(at)
                    );
                    shared += 1;
                }
            }
        }
    }
    assert!(shared > 60_000);
}

#[test]
fn sample_distance_is_query_bounds_independent() {
    let field = everything();
    let whole = compose(&field, IVec3::new(-60, -20, -60), IVec3::splat(120), 1);
    for corner in [
        IVec3::new(0, 0, 0),
        IVec3::new(41, 17, 77),
        IVec3::new(90, 50, 3),
    ] {
        let part = compose(&field, whole.origin + corner, IVec3::splat(23), 1);
        for index in 0..23 * 23 * 23 {
            let at = IVec3::new(index % 23, index / 529, (index / 23) % 23);
            assert_eq!(
                part.get(at).to_bits(),
                whole.get(at + corner).to_bits(),
                "{}",
                part.position(at)
            );
        }
    }
}

#[test]
fn landscape_passes_through_samples_smoothly() {
    let field = ground(1, |x, _| if x == 10.0 { 4.0 } else { 0.0 });
    let mut heights = HeightSampler::new(&field);
    assert_eq!(heights.height(40, 0), 4.0);
    assert_eq!(heights.height(44, 0), 0.0);
    assert_eq!(heights.height(42, 0), 4.0 * 9.0 / 16.0);
    assert!(
        heights.height(-64 * 4 - 1, 0).is_nan(),
        "past the last tile"
    );
}

#[test]
fn slope_samples_match_signed_distance() {
    let field = ground(1, |x, _| x * 0.75);
    let distance = distance_at(&field, Vec3::new(0.0, 5.0, 0.0));
    assert!((distance - 4.0).abs() < 1e-3, "{distance}");
}

#[test]
fn brick_offsets_reach_between_samples() {
    let mut field = ground(1, |_, _| 0.0);
    put_brick(&mut field, Layer::Under, 2, IVec3::ZERO, |at| {
        let dug = at == IVec3::new(4, 0, 4);
        (if dug { 1.0 } else { 0.0 }, KEEP_MATERIAL)
    });
    let at = |x: f32, z: f32| distance_at(&field, Vec3::new(x, 0.0, z));
    assert_eq!(at(4.0, 4.0), 1.0);
    assert_eq!(at(4.25, 4.0), 0.75);
    assert_eq!(at(4.5, 4.5), 0.25);
    assert_eq!(at(5.0, 4.0), 0.0);
}

#[test]
fn first_brick_samples_extend_into_missing_neighbor() {
    let mut field = ground(1, |_, _| 0.0);
    put_brick(&mut field, Layer::Under, 2, IVec3::ZERO, |at| {
        (if at.x == 0 { 1.0 } else { 0.0 }, KEEP_MATERIAL)
    });
    let distance = distance_at(&field, Vec3::new(-0.25, 0.0, 3.0));
    assert_eq!(distance, 0.75);
    assert_eq!(distance_at(&field, Vec3::new(-1.0, 0.0, 3.0)), 0.0);
}

#[test]
fn bricks_supply_ground_without_landscape() {
    let mut field = TerrainField::new();
    put_brick(&mut field, Layer::Under, 0, IVec3::ZERO, |at| {
        (if at.y < 8 { -2.0 } else { 0.0 }, DIRT)
    });
    assert_eq!(distance_at(&field, Vec3::new(2.0, 1.0, 2.0)), -1.0);
    assert_eq!(distance_at(&field, Vec3::new(2.0, 3.0, 2.0)), 1.0);
    assert_eq!(distance_at(&field, Vec3::new(2.0, 9.0, 2.0)), AIR);
}

fn surface(field: &TerrainField, x: f32, z: f32) -> f32 {
    let (mut low, mut high) = (-60.0f32, 60.0f32);
    for _ in 0..40 {
        let middle = (low + high) * 0.5;
        if distance_at(field, Vec3::new(x, middle, z)) < 0.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

#[test]
fn road_cuts_and_fills_to_curve() {
    let mut field = ground(1, |x, _| x * 0.5);
    let road = ribbon(
        RibbonMode::Flatten,
        &[Vec3::new(-30.0, 3.0, 0.0), Vec3::new(30.0, 3.0, 0.0)],
        5.0,
        0.0,
    );
    field.set_features(vec![Feature::new(1, road)]);
    for (x, z) in [(-20.0, 0.0), (20.0, 4.0), (0.0, -5.0)] {
        assert!((surface(&field, x, z) - 3.0).abs() < 1e-3, "at {x}, {z}");
    }
    let middle = surface(&field, 20.0, 7.0);
    assert!((middle - 6.5).abs() < 0.3, "{middle}");
    assert!((surface(&field, 20.0, 9.5) - 10.0).abs() < 1e-3);
}

#[test]
fn road_preserves_ground_inside_bend() {
    let around = |angle: f32| {
        let (sin, cos) = angle.sin_cos();
        Vec3::new(cos * 14.0, angle * 3.0, sin * 14.0)
    };
    let points: Vec<Vec3> = (0..=24).map(|step| around(step as f32 * 0.14)).collect();
    let points = points.iter().map(|position| RibbonPoint {
        position: *position,
        half_width: 3.0,
        depth: 0.0,
    });
    let road = Ribbon::new(RibbonMode::Flatten, points.collect(), 20.0);
    let road = FeatureKind::Ribbon(road);
    let mut field = ground(1, |_, _| 0.0);
    field.set_features(vec![Feature::new(1, road)]);
    let heights: Vec<f32> = (-16..=16)
        .map(|step| surface(&field, step as f32 * 0.5, 0.0))
        .collect();
    let steepest = heights
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max);
    assert!(steepest < 1.0, "{steepest} m in half a metre: {heights:?}");
}

#[test]
fn riverbed_drops_uniformly_across_cliff() {
    let points: Vec<Vec3> = (-20..=20)
        .map(|x| Vec3::new(x as f32, if x < 0 { 0.0 } else { -20.0 }, 0.0))
        .collect();
    let mut field = ground(1, |_, _| 5.0);
    let river = ribbon(RibbonMode::Flatten, &points, 5.0, 0.0);
    field.set_features(vec![Feature::new(1, river)]);
    for z in [0.0, 2.0, 4.0] {
        for (x, height) in [(-4.0, 0.0), (-2.0, 0.0), (1.0, -20.0), (3.0, -20.0)] {
            let found = surface(&field, x, z);
            assert!((found - height).abs() < 0.3, "{found} at {x}, {z}");
        }
    }
}

#[test]
fn riverbed_carves_to_depth_without_fill() {
    let mut field = ground(1, |x, _| if x < 0.0 { 6.0 } else { -20.0 });
    let river = ribbon(
        RibbonMode::Carve,
        &[Vec3::new(-40.0, 6.0, 0.0), Vec3::new(40.0, 6.0, 0.0)],
        8.0,
        3.0,
    );
    field.set_features(vec![Feature::new(1, river)]);
    assert!((surface(&field, -20.0, 0.0) - 3.0).abs() < 1e-3);
    assert!((surface(&field, -20.0, 8.0) - 6.0).abs() < 0.05);
    assert!((surface(&field, 20.0, 0.0) + 20.0).abs() < 1e-3);
}

#[test]
fn tunnel_preserves_overlying_ground() {
    let mut field = ground(1, |_, _| 20.0);
    let tunnel = ribbon(
        RibbonMode::Tunnel,
        &[Vec3::new(-30.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)],
        3.0,
        0.0,
    );
    field.set_features(vec![Feature::new(1, tunnel)]);
    let at = |y: f32| distance_at(&field, Vec3::new(2.0, y, 0.0));
    assert!(at(0.0) > 2.0, "open inside");
    assert!(at(4.0) < 0.0 && at(19.0) < 0.0, "solid over it");
    assert!(at(21.0) > 0.0);
}

#[test]
fn feature_move_restores_original_terrain() {
    let mut field = everything();
    let before = compose(&field, IVec3::splat(-50), IVec3::splat(100), 1);
    let features = field.features().to_vec();
    field.set_features(Vec::new());
    field.set_features(features);
    let after = compose(&field, IVec3::splat(-50), IVec3::splat(100), 1);
    assert!(
        before
            .distance
            .iter()
            .zip(&after.distance)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
}

#[test]
fn top_layer_determines_material() {
    let mut field = ground(1, |_, _| 0.0);
    let material = |field: &TerrainField, point: Vec3| {
        Materials::new(field, point - Vec3::ONE, point + Vec3::ONE)
            .at(point, 0.0)
            .material()
    };
    let point = Vec3::new(3.0, 0.0, 3.0);
    assert_eq!(material(&field, point), GRASS);
    put_brick(&mut field, Layer::Under, 0, IVec3::ZERO, |_| (0.0, 11));
    assert_eq!(material(&field, point), 11);
    let mut road = Feature::new(
        1,
        ribbon(
            RibbonMode::Flatten,
            &[Vec3::ZERO, Vec3::new(9.0, 0.0, 9.0)],
            2.0,
            0.0,
        ),
    );
    road.material = 12;
    field.set_features(vec![road]);
    assert_eq!(material(&field, point), 12);
    put_brick(&mut field, Layer::Over, 1, IVec3::ZERO, |_| (0.0, 13));
    assert_eq!(material(&field, point), 13);
    assert_eq!(material(&field, Vec3::new(-20.0, 0.0, 0.0)), GRASS);
}

#[test]
fn excavation_exposes_subsurface_material() {
    let mut field = ground(1, |_, _| 10.0);
    put_brick(&mut field, Layer::Under, 2, IVec3::ZERO, |_| {
        (4.0, KEEP_MATERIAL)
    });
    let mut materials = Materials::new(&field, Vec3::ZERO, Vec3::splat(12.0));
    assert_eq!(materials.at(Vec3::new(5.0, 6.0, 5.0), 0.0).material(), DIRT);
    assert_eq!(
        materials.at(Vec3::new(5.0, 9.9, 5.0), 0.0).material(),
        GRASS
    );
}

#[test]
fn flatten_cut_extends_under_banks() {
    let mut field = ground(1, |_, _| 10.0);
    let points = [Vec3::new(-20.0, 6.0, 0.0), Vec3::new(20.0, 6.0, 0.0)];
    let mut path = Feature::new(1, ribbon(RibbonMode::Flatten, &points, 2.0, 0.0));
    path.material = KEEP_MATERIAL;
    field.set_features(vec![path]);
    let mut materials = Materials::new(&field, Vec3::splat(-12.0), Vec3::splat(12.0));
    for (z, height) in [(0.0, 6.0), (4.0, 8.0)] {
        let mut at = |down: f32| {
            materials
                .at(Vec3::new(0.0, height - down, z), 0.0)
                .material()
        };
        assert_eq!([at(0.0), at(2.0)], [GRASS, DIRT], "{z} m across");
    }
}

#[test]
fn riverbed_excludes_underlying_cave_roof() {
    const GRAVEL: u8 = TerrainMaterial::GRAVEL.index();
    let mut field = ground(1, |_, _| 10.0);
    let points = [Vec3::new(-20.0, 9.0, 0.0), Vec3::new(20.0, 9.0, 0.0)];
    let mut river = Feature::new(1, ribbon(RibbonMode::Carve, &points, 3.0, 1.5));
    river.material = GRAVEL;
    field.set_features(vec![river]);
    let mut materials = Materials::new(&field, Vec3::splat(-12.0), Vec3::splat(12.0));
    let mut at = |height: f32| materials.at(Vec3::new(0.0, height, 0.0), 0.0).material();
    assert_eq!([at(7.5), at(4.0)], [GRAVEL, DIRT]);
}

#[test]
fn steep_rock_recession_is_not_excavation() {
    const ROCK: u8 = TerrainMaterial::ROCK.index();
    let mut field = ground(1, |x, _| x * 3.0);
    crate::landscape::lay(&mut field, IVec2::splat(-64), IVec2::splat(63), |at| {
        HeightSample {
            height: at.x as f32 * 3.0,
            surface: ROCK,
            under: DIRT,
            traits: GroundTraits::default(),
        }
    });
    put_brick(&mut field, Layer::Under, 2, IVec3::ZERO, |_| {
        (-4.0, KEEP_MATERIAL)
    });
    let mut materials = Materials::new(&field, Vec3::ZERO, Vec3::splat(24.0));
    let mut into = |metres: f32| {
        let point = Vec3::new(5.0, 15.0, 5.0) + Vec3::new(3.0, -1.0, 0.0).normalize() * metres;
        materials.at(point, 0.0).material()
    };
    assert_eq!([into(0.1), into(0.5)], [ROCK, ROCK]);
    assert_eq!(into(3.5), DIRT);
}

#[test]
fn border_blends_neighboring_samples() {
    let mut field = ground(1, |_, _| 0.0);
    crate::landscape::lay(&mut field, IVec2::splat(-64), IVec2::splat(63), |at| {
        HeightSample {
            height: 0.0,
            surface: if at.x < 10 { GRASS } else { DIRT },
            under: DIRT,
            traits: GroundTraits::default(),
        }
    });
    let mut materials = Materials::new(&field, Vec3::splat(-1.0), Vec3::splat(20.0));
    let mut grass = |x: f32, across: f32| {
        let mix = materials.at(Vec3::new(x, 0.0, 5.0), across).mix;
        let total: f32 = mix.parts().map(|(_, share)| share).sum();
        assert!((total - 1.0).abs() < 1e-4, "{total}");
        mix.amount(GRASS)
    };
    assert_eq!([grass(9.0, 0.0), grass(10.0, 0.0)], [1.0, 0.0]);
    assert!((grass(9.25, 0.0) - 0.75).abs() < 1e-4);
    assert!((grass(9.5, 8.0) - 0.5).abs() < 0.13);
    assert_eq!([grass(3.0, 8.0), grass(16.0, 8.0)], [1.0, 0.0]);
}

#[test]
fn worn_road_edges_fade_and_wander() {
    const ROAD: u8 = 12;
    let shares = |softness: f32, breakup: f32| {
        let points = [Vec3::new(-60.0, 0.0, 0.0), Vec3::new(60.0, 0.0, 0.0)];
        let points = points.map(|position| RibbonPoint {
            position,
            half_width: 2.0,
            depth: 0.0,
        });
        let road = Ribbon::new(RibbonMode::Flatten, points.into(), 4.0).worn(softness, breakup);
        let mut road = Feature::new(1, FeatureKind::Ribbon(road));
        road.material = ROAD;
        let mut field = ground(1, |_, _| 0.0);
        field.set_features(vec![road]);
        let mut materials = Materials::new(&field, Vec3::splat(-50.0), Vec3::splat(50.0));
        (0..80)
            .map(|step| {
                let x = step as f32 - 40.0;
                (0..35)
                    .map(|out| {
                        let at = Vec3::new(x, 0.0, out as f32 * 0.2);
                        materials.at(at, 0.0).mix.amount(ROAD)
                    })
                    .collect::<Vec<f32>>()
            })
            .collect::<Vec<_>>()
    };
    let mixed = |row: &Vec<f32>| {
        row.iter()
            .filter(|share| (0.02..0.98).contains(*share))
            .count()
    };
    let width = |row: &Vec<f32>| row.iter().sum::<f32>() * 0.2;
    let spread = |rows: &[Vec<f32>]| {
        let widths: Vec<f32> = rows.iter().map(width).collect();
        widths.iter().copied().fold(f32::MIN, f32::max)
            - widths.iter().copied().fold(f32::MAX, f32::min)
    };
    let (clean, soft, broken) = (shares(0.0, 0.0), shares(1.0, 0.0), shares(0.0, 1.0));
    assert!(mixed(&clean[0]) <= 5, "{:?}", clean[0]);
    assert!((8..=12).contains(&mixed(&soft[0])), "{:?}", soft[0]);
    assert!((width(&soft[0]) - width(&clean[0])).abs() < 0.15);
    assert!(
        spread(&clean) < 0.05 && spread(&broken) > 0.8,
        "{}",
        spread(&broken)
    );
    for row in &broken {
        assert_eq!(row[30], 0.0, "nothing past the shoulder, 6 m out");
    }
}

#[test]
fn soft_road_fades_out_within_narrow_shoulder() {
    const ROAD: u8 = 12;
    for shoulder in [0.0, 1.0, 3.0] {
        let points = [Vec3::new(-60.0, 0.0, 0.0), Vec3::new(60.0, 0.0, 0.0)];
        let points = points.map(|position| RibbonPoint {
            position,
            half_width: 10.0,
            depth: 0.0,
        });
        let road = Ribbon::new(RibbonMode::Flatten, points.into(), shoulder).worn(1.0, 0.0);
        let mut road = Feature::new(1, FeatureKind::Ribbon(road));
        road.material = ROAD;
        let mut field = ground(1, |_, _| 0.0);
        field.set_features(vec![road]);
        let mut materials = Materials::new(&field, Vec3::splat(-50.0), Vec3::splat(50.0));
        let shares: Vec<f32> = (0..80)
            .map(|out| {
                let at = Vec3::new(0.0, 0.0, out as f32 * 0.2);
                materials.at(at, 0.0).mix.amount(ROAD)
            })
            .collect();
        assert_eq!(shares[0], 1.0);
        assert_eq!(shares[79], 0.0);
        let steepest = shares.windows(2).map(|pair| pair[0] - pair[1]);
        let steepest = steepest.fold(0.0, f32::max);
        assert!(steepest < 0.05, "shoulder {shoulder}: {shares:?}");
    }
}

#[test]
fn rules_apply_only_to_unpainted_ground() {
    const ROCK: TerrainMaterial = TerrainMaterial::ROCK;
    const SNOW: TerrainMaterial = TerrainMaterial::SNOW;
    let mut field = ground(1, |x, _| if x > 20.0 { (x - 20.0) * 1.5 } else { 0.0 });
    let rule = MaterialRule {
        material: ROCK,
        slope: Some([40.0, 90.0]),
        breakup: 0.0,
        ..MaterialRule::default()
    };
    let at = |field: &TerrainField, x: f32| {
        let point = Vec3::new(x, ((x - 20.0) * 1.5).max(0.0), 0.0);
        Materials::new(field, point, point)
            .at(point, 0.0)
            .material()
    };
    assert_eq!(at(&field, 40.0), GRASS);
    assert!(field.edit_palette(|palette| palette.rules.push(rule.clone())));
    assert_eq!([at(&field, 0.0), at(&field, 40.0)], [GRASS, ROCK.index()]);

    let high = MaterialRule {
        material: SNOW,
        over: vec![ROCK],
        slope: None,
        height: Some([45.0, 1e4]),
        ..rule
    };
    field.edit_palette(|palette| palette.rules.push(high));
    assert_eq!(
        [at(&field, 40.0), at(&field, 58.0)],
        [ROCK.index(), SNOW.index()]
    );

    let paint = Brush {
        center: Vec3::new(58.0, 57.0, 0.0),
        radius: 6.0,
        falloff: 0.0,
        strength: 1.0,
        material: TerrainMaterial::MUD,
        ..Brush::default()
    };
    crate::sculpt::sculpt(&mut field, SculptOp::Paint, &paint);
    assert_eq!(at(&field, 58.0), TerrainMaterial::MUD.index());
}

pub(crate) fn slope(rise: f32, material: TerrainMaterial) -> TerrainField {
    let mut field = ground(1, |x, _| x * rise);
    field.edit_palette(|palette| {
        palette.rules = vec![MaterialRule {
            material,
            ..MaterialRule::default()
        }];
    });
    field
}

#[test]
fn bedding_affects_only_steep_rock() {
    let origin = IVec3::new(-40, -40, -40);
    let moved = |rise: f32, material| {
        let samples = compose(&slope(rise, material), origin, IVec3::splat(80), 1);
        let grass = compose(
            &slope(rise, TerrainMaterial::GRASS),
            origin,
            IVec3::splat(80),
            1,
        );
        samples
            .distance
            .iter()
            .zip(&grass.distance)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    };
    let steep = moved(2.0, TerrainMaterial::ROCK);
    let rugged = TerrainMaterial::ROCK.default_ruggedness();
    assert!(steep > rugged * 0.6 && steep <= rugged + 1e-4, "{steep}");
    assert_eq!(moved(0.4, TerrainMaterial::ROCK), 0.0);
    assert_eq!(moved(2.0, TerrainMaterial::SAND), 0.0);
}

#[test]
fn smoothed_rock_matches_height_samples() {
    let mut field = slope(2.0, TerrainMaterial::ROCK);
    field.edit_palette(|palette| {
        palette.change(TerrainMaterial::ROCK, |entry| entry.ruggedness = Some(0.0));
    });
    let samples = compose(&field, IVec3::ZERO, IVec3::splat(8), 1);
    let place = IVec3::new(4, 6, 2);
    let expected = (6.0 * QUARTER - 4.0 * QUARTER * 2.0) / 5f32.sqrt();
    assert!((samples.get(place) - expected).abs() < 1e-4);
}

#[test]
fn rock_shape_matches_across_lods() {
    let field = slope(1.6, TerrainMaterial::ROCK);
    let fine = compose(&field, IVec3::splat(-32), IVec3::splat(65), 1);
    for stride in [2, 4, 8, 16] {
        let coarse = compose(
            &field,
            IVec3::splat(-32),
            IVec3::splat(64 / stride + 1),
            stride,
        );
        for (index, distance) in coarse.distance.iter().enumerate() {
            let index = index as i32;
            let side = coarse.size.x;
            let at = IVec3::new(index % side, index / (side * side), index / side % side);
            assert_eq!(*distance, fine.get(at * stride), "{at} at {stride}");
        }
    }
}

#[test]
fn cliff_spans_enclose_rock() {
    let mut field = ground(1, |x, z| {
        30.0 * ((x + (z * 0.3).sin() * 4.0) / 3.0).clamp(0.0, 1.0)
    });
    field.edit_palette(|palette| {
        palette.rules = vec![MaterialRule {
            material: TerrainMaterial::ROCK,
            ..MaterialRule::default()
        }];
    });
    let samples = compose(
        &field,
        IVec3::new(-32, -40, -32),
        IVec3::new(64, 200, 64),
        1,
    );
    for z in 0..64 {
        for x in 0..64 {
            let at = samples.position(IVec3::new(x, 0, z));
            let column = glam::Vec2::new(at.x, at.z);
            let spans = crate::surface::surface_spans(&field, column, column);
            for y in 0..199 {
                let (here, over) = (IVec3::new(x, y, z), IVec3::new(x, y + 1, z));
                let (below, above) = (samples.get(here), samples.get(over));
                if (below < 0.0) != (above < 0.0) {
                    let part = below / (below - above);
                    let height = samples.position(here).y + part * QUARTER;
                    assert!(
                        spans
                            .iter()
                            .any(|(low, high)| (*low..=*high).contains(&height)),
                        "{height} at {column} is outside {spans:?}"
                    );
                }
            }
        }
    }
}

fn block(mode: StampMode, at: Vec3) -> Stamp {
    Stamp {
        mode,
        position: at,
        rotation: Quat::IDENTITY,
        size: Vec3::new(20.0, 10.0, 20.0),
        picture: Picture::new(2, 2, vec![1.0; 4]),
        falloff: 0.0,
        bare_from: 0.0,
    }
}

#[test]
fn stamp_shapes_landscape_by_mode() {
    let height = |mode, y: f32| {
        let mut field = ground(1, |x, _| if x < 0.0 { 2.0 } else { 14.0 });
        let stamp = block(mode, Vec3::new(0.0, y, 0.0));
        field.set_features(vec![Feature::new(1, FeatureKind::Stamp(stamp))]);
        [-5.0, 5.0, 30.0].map(|x| surface(&field, x, 0.0))
    };
    let close = |got: [f32; 3], wanted: [f32; 3]| {
        assert!(
            got.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 0.02),
            "{got:?}, not {wanted:?}"
        );
    };
    close(height(StampMode::Add, 50.0), [12.0, 24.0, 14.0]);
    close(height(StampMode::Raise, 0.0), [10.0, 14.0, 14.0]);
    close(height(StampMode::Lower, 0.0), [2.0, 10.0, 14.0]);
    close(height(StampMode::Replace, 0.0), [10.0, 10.0, 14.0]);
}

#[test]
fn stamp_bounds_tightly_enclose_heights() {
    let side = 33;
    let heights = (0..side * side)
        .map(|at| {
            let of = |v: usize| (v as f32 * 0.4).sin();
            of(at % side) * of(at / side) * 0.5 + 0.3
        })
        .collect::<Vec<_>>();
    let modes = [
        StampMode::Add,
        StampMode::Raise,
        StampMode::Lower,
        StampMode::Replace,
    ];
    for (turn, mode) in modes.into_iter().enumerate() {
        let stamp = Stamp {
            size: Vec3::new(90.0, 40.0, 60.0),
            rotation: Quat::from_rotation_y(turn as f32 * 0.8 + 0.3),
            picture: Picture::new(side as u32, side as u32, heights.clone()),
            falloff: 0.6,
            ..block(mode, Vec3::new(7.0, 3.0, -4.0))
        };
        let laid = Laid::new(&stamp);
        let mut slack = 0.0f32;
        for at in 0..256 {
            let low = Vec2::new((at % 16) as f32, (at / 16) as f32) * 8.0 - 64.0;
            let (bottom, top) = stamped_range(&laid, low, low + 8.0, (1.0, 5.0));
            let (mut least, mut most) = (f32::MAX, f32::MIN);
            for step in 0..289 {
                let column = low + Vec2::new((step % 17) as f32, (step / 17) as f32) * 0.5;
                for height in [1.0, 2.5, 5.0] {
                    let height = stamped(&laid, column, height);
                    (least, most) = (least.min(height), most.max(height));
                }
            }
            assert!(
                bottom <= least + 1e-3 && top >= most - 1e-3,
                "{mode:?} at {low}: {least}..{most} outside {bottom}..{top}"
            );
            slack = slack.max(least - bottom).max(top - most);
        }
        assert!(slack < 25.0, "{mode:?}: {slack}");
    }
}

#[test]
fn road_overrides_stamp_regardless_of_order() {
    let mut field = ground(1, |_, _| 0.0);
    let road = ribbon(
        RibbonMode::Flatten,
        &[Vec3::new(-20.0, 4.0, 0.0), Vec3::new(20.0, 4.0, 0.0)],
        2.0,
        0.0,
    );
    field.set_features(vec![
        Feature {
            order: 5,
            ..Feature::new(1, FeatureKind::Stamp(block(StampMode::Add, Vec3::ZERO)))
        },
        Feature::new(2, road),
    ]);
    assert!((surface(&field, 0.0, 0.0) - 4.0).abs() < 0.02);
    assert!((surface(&field, 0.0, 8.0) - 10.0).abs() < 0.02);
}

#[test]
fn stamp_exposes_steep_sides_before_rules() {
    let side = 41;
    let heights = (0..side * side)
        .map(|at| {
            let from = |v: usize| (v as f32 - 20.0).abs();
            let out = from(at % side).max(from(at / side));
            ((20.0 - out) / 10.0).min(1.0)
        })
        .collect::<Vec<_>>();
    let stamp = Stamp {
        size: Vec3::new(40.0, 10.0, 40.0),
        picture: Picture::new(side as u32, side as u32, heights),
        bare_from: 30.0,
        ..block(StampMode::Add, Vec3::ZERO)
    };
    let mut field = ground(1, |_, _| 0.0);
    field.set_features(vec![Feature {
        material: TerrainMaterial::ROCK.index(),
        ..Feature::new(1, FeatureKind::Stamp(stamp))
    }]);
    let material = |field: &TerrainField, point: Vec3| {
        Materials::new(field, point - Vec3::ONE, point + Vec3::ONE)
            .at(point, 0.0)
            .material()
    };
    let bare = material(&ground(1, |_, _| 0.0), Vec3::ZERO);
    let (top, flank) = (Vec3::new(0.0, 10.0, 0.0), Vec3::new(15.0, 5.0, 0.0));
    assert_ne!(bare, TerrainMaterial::ROCK.index());
    assert_eq!(material(&field, top), bare);
    assert_eq!(material(&field, flank), TerrainMaterial::ROCK.index());
    let inside = flank - Vec3::Y * 4.0;
    assert_eq!(material(&field, inside), TerrainMaterial::ROCK.index());
    assert_eq!(material(&field, Vec3::new(25.0, 0.0, 0.0)), bare);
    let rule = MaterialRule {
        material: TerrainMaterial::SAND,
        slope: Some([30.0, 90.0]),
        breakup: 0.0,
        ..MaterialRule::default()
    };
    field.edit_palette(|palette| palette.rules.push(rule));
    assert_eq!(material(&field, flank), TerrainMaterial::SAND.index());
}

#[test]
fn open_ended_rule_includes_scale_maximum() {
    let mut field = ground(48, |x, _| x.max(0.0) * 20.0);
    let rule = |slope: [f32; 2], material: TerrainMaterial| MaterialRule {
        material,
        slope: Some(slope),
        softness: 1.0,
        breakup: 1.0,
        ..MaterialRule::default()
    };
    field.edit_palette(|palette| {
        palette.rules = vec![
            rule([0.0, 30.0], TerrainMaterial::SAND),
            rule([45.0, 90.0], TerrainMaterial::SLATE),
        ];
    });
    let mut materials = Materials::new(&field, Vec3::splat(-60.0), Vec3::new(60.0, 400.0, 60.0));
    for z in -40..40 {
        let level = Vec3::new(-20.0, 0.0, z as f32);
        let face = Vec3::new(10.0, 200.0, z as f32);
        assert_eq!(
            materials.at(level, 0.0).material(),
            TerrainMaterial::SAND.index()
        );
        assert_eq!(
            materials.at(face, 0.0).material(),
            TerrainMaterial::SLATE.index()
        );
    }
}

#[test]
fn coarse_samples_match_fine_at_any_origin() {
    let mut field = TerrainField::new();
    let block = Shape::Block {
        position: Vec3::new(0.0, -20.0, 0.0),
        rotation: Quat::IDENTITY,
        size: Vec3::new(120.0, 40.0, 120.0),
    };
    fill(&mut field, &block, Some(TerrainMaterial::ROCK));
    for start in [IVec3::ZERO, IVec3::new(0, 1, 0), IVec3::new(3, -2, 5)] {
        let origin = IVec3::new(20, -8, 20) + start;
        for stride in [2, 4, 8] {
            let coarse = compose(&field, origin, IVec3::splat(4), stride);
            let fine = compose(&field, origin, IVec3::splat(3 * stride + 1), 1);
            for index in 0..64 {
                let at = IVec3::new(index % 4, index / 16, index / 4 % 4);
                let (a, b) = (coarse.get(at), fine.get(at * stride));
                assert!((a - b).abs() < 1e-3, "{a} for {b}, {at} by {stride}");
            }
        }
    }
}

#[test]
fn distance_beyond_hollow_ignores_query_bounds() {
    let tunnel = ribbon(
        RibbonMode::Tunnel,
        &[Vec3::new(-20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)],
        2.0,
        0.0,
    );
    let cave = FeatureKind::Solid {
        shape: Shape::Ball {
            center: Vec3::ZERO,
            radius: 2.0,
        },
        cut: true,
        blend: 0.0,
    };
    for kind in [tunnel, cave] {
        let mut field = ground(1, |_, _| 30.0);
        field.set_features(vec![Feature::new(1, kind)]);
        let whole = compose(&field, IVec3::splat(-40), IVec3::splat(81), 1);
        for height in 0..40 {
            let alone = distance_at(&field, Vec3::Y * height as f32 * 0.25);
            let among = whole.get(IVec3::new(40, 40 + height, 40));
            assert_eq!(alone, among, "{height} quarters of a metre up");
        }
    }
}
