use std::sync::Arc;
use std::time::Instant;

use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    RiverPoint, SHORE_SPEED, WATER_BLOCK, WaterOrder, WaterSurface,
};
use glam::{IVec2, Vec2, Vec3};

use super::settle;
use super::shallow::{Block, Held, Shallow};
use crate::landscape::lay_heights;

pub(super) fn land(half: i32, height: impl Fn(f32, f32) -> f32) -> TerrainField {
    let side = half * 2 + 1;
    let heights: Vec<f32> = (0..side * side)
        .map(|index| height((index % side - half) as f32, (index / side - half) as f32))
        .collect();
    let mut field = TerrainField::default();
    lay_heights(
        &mut field,
        IVec2::splat(-half),
        IVec2::splat(side),
        &heights,
        TerrainMaterial::GRASS,
    );
    field
}

fn wet_area(water: &WaterSurface, half: i32) -> usize {
    (-half..=half)
        .flat_map(|z| (-half..=half).map(move |x| (x, z)))
        .filter(|(x, z)| water.at(*x as f32, *z as f32).is_some())
        .count()
}

fn bowls() -> TerrainField {
    land(48, |x, z| {
        let bowl = |at: f32| Vec2::new(x - at, z).length() * 0.5 - 10.0;
        bowl(-24.0).min(bowl(24.0)).min(0.0)
    })
}

#[test]
fn lake_fill_stays_in_connected_basin() {
    let lake = settle(
        &bowls(),
        &WaterOrder::Lake {
            seed: Vec3::new(-24.0, -4.0, 0.0),
            reach: 200.0,
        },
    );
    let middle = lake.at(-24.0, 0.0).unwrap();
    assert!((middle.surface - -4.0).abs() < 1e-3);
    assert!(
        (middle.surface - middle.bed - 6.0).abs() < 0.3,
        "{middle:?}"
    );
    assert!(lake.at(24.0, 0.0).is_none());
    let area = wet_area(&lake, 48) as f32;
    let expected = std::f32::consts::PI * 12.0 * 12.0;
    assert!((area / expected - 1.0).abs() < 0.1, "{area} for {expected}");
}

#[test]
fn lake_stops_at_reach() {
    let lake = settle(
        &land(64, |_, _| -5.0),
        &WaterOrder::Lake {
            seed: Vec3::ZERO,
            reach: 20.0,
        },
    );
    assert!(lake.at(18.0, 0.0).is_some());
    assert!(lake.at(23.0, 0.0).is_none());
}

#[test]
fn lake_does_not_run_off_map() {
    let lake = settle(
        &land(40, |_, _| -3.0),
        &WaterOrder::Lake {
            seed: Vec3::ZERO,
            reach: 300.0,
        },
    );
    assert!(lake.at(34.0, -34.0).is_some());
    assert!(lake.at(44.0, 0.0).is_none());
}

#[test]
fn sea_excludes_disconnected_basins() {
    let island = land(96, |x, z| {
        let out = Vec2::new(x, z).length();
        if out < 20.0 {
            -6.0
        } else {
            10.0 - (out - 20.0) * 0.4
        }
    });
    let sea = settle(&island, &WaterOrder::Sea { level: 0.0 });
    assert!(sea.at(0.0, 0.0).is_none());
    assert!(sea.at(80.0, 0.0).is_some());
    assert_eq!(sea.at(50_000.0, 0.0).unwrap().surface, 0.0);
}

fn beach_seconds(depth: f32, slope: f32) -> f32 {
    let slow = SHORE_SPEED * SHORE_SPEED / 9.81;
    let run = |depth: f32| 2.0 * (depth / 9.81).sqrt() / slope;
    slow / slope / SHORE_SPEED + run(depth) - run(slow)
}

#[test]
fn shore_wave_speed_scales_with_depth() {
    const SLOPE: f32 = 0.1;
    for bearing in [0.0f32, 0.6, std::f32::consts::FRAC_PI_4] {
        let up = Vec2::from_angle(bearing);
        let rise = |x: f32, z: f32| Vec2::new(x, z).dot(up) * SLOPE;
        let field = land(64, |x, z| rise(x, z).clamp(-10.0, 10.0));
        let reach = 60.0;
        let seed = -up * 20.0;
        let order = WaterOrder::Lake {
            seed: Vec3::new(seed.x, 0.0, seed.y),
            reach,
        };
        let lake = settle(&field, &order);
        for depth in [0.5f32, 1.5, 3.0] {
            let at = (-up * depth / SLOPE).round().as_ivec2();
            let depth = -rise(at.x as f32, at.y as f32);
            let block = &lake.blocks[&at.div_euclid(IVec2::splat(WATER_BLOCK))];
            let local = at.rem_euclid(IVec2::splat(WATER_BLOCK));
            let index = (local.y * WATER_BLOCK + local.x) as usize;
            let found = block.shore.as_ref().expect("a shore is near")[index];
            let expected = beach_seconds(depth, SLOPE);
            assert!(
                (found - expected).abs() < 0.06 * expected + 0.25,
                "{found} s for {expected} s, {depth} m deep at {bearing}"
            );
        }
    }
}

fn closed_pool(depth: impl Fn(i32, i32) -> f32) -> Shallow {
    let blocks = (0..4)
        .map(|index| {
            let at = IVec2::new(index % 2, index / 2);
            Block {
                at,
                bed: [0.0; 256],
                drag: [0.02; 256],
                held: vec![Held::Free; 256],
                soak: [0.0; 256],
                roof: None,
                awake: true,
                depth: std::array::from_fn(|cell| {
                    let cell = cell as i32;
                    depth(at.x * 16 + cell % 16, at.y * 16 + cell / 16)
                }),
                across: [0.0; 256],
                down: [0.0; 256],
            }
        })
        .collect();
    Shallow::new(1.0, blocks, false)
}

fn volume(run: &Shallow) -> f64 {
    run.blocks
        .iter()
        .flat_map(|block| block.depth.iter())
        .map(|depth| f64::from(*depth))
        .sum()
}

#[test]
fn closed_basin_settles_without_volume_loss() {
    let mut pool = closed_pool(|x, _| if x < 16 { 2.0 } else { 0.5 });
    let before = volume(&pool);
    for _ in 0..6000 {
        let step = pool.longest_step();
        pool.step(step);
    }
    let after = volume(&pool);
    assert!((after / before - 1.0).abs() < 1e-3, "{before} to {after}");
    for block in &pool.blocks {
        for depth in block.depth {
            assert!((depth - 1.25).abs() < 0.05, "{depth}");
        }
    }
}

fn river_along(points: Arc<[RiverPoint]>) -> WaterOrder {
    WaterOrder::River {
        points,
        speed: 1.5,
        still: Vec::new(),
    }
}

pub(super) fn channel(fall: f32, depth: f32) -> (TerrainField, WaterOrder) {
    let field = land(112, |x, z| {
        let bank = -x * fall + 1.0;
        if z.abs() <= 6.0 {
            -x * fall - depth
        } else {
            bank
        }
    });
    let points: Arc<[RiverPoint]> = (-10..=10)
        .map(|index| {
            let x = index as f32 * 10.0;
            RiverPoint {
                position: Vec3::new(x, -x * fall, 0.0),
                half_width: 6.0,
                depth,
            }
        })
        .collect();
    (field, river_along(points))
}

#[test]
fn river_runs_down_channel_at_speed() {
    let (field, order) = channel(0.01, 1.0);
    let river = settle(&field, &order);
    for x in [-40.0, 0.0, 40.0] {
        let point = river.at(x, 0.0).expect("water in the channel");
        assert!((0.8..2.4).contains(&point.velocity.x), "{x}: {point:?}");
        assert!(point.velocity.z.abs() < 0.3, "{x}: {point:?}");
        assert!((point.surface - -x * 0.01).abs() < 0.5, "{x}: {point:?}");
        assert!(river.at(x, 12.0).is_none(), "out of its banks at {x}");
    }
}

#[test]
fn steep_river_is_faster_and_whiter() {
    let middle = |fall| {
        let (field, order) = channel(fall, 1.0);
        settle(&field, &order).at(20.0, 0.0).unwrap()
    };
    let (gentle, steep) = (middle(0.005), middle(0.15));
    assert!(
        steep.velocity.x > gentle.velocity.x * 1.5,
        "{gentle:?} {steep:?}"
    );
    assert!(steep.foam > gentle.foam + 0.3, "{gentle:?} {steep:?}");
}

#[test]
fn flow_diverts_around_rock() {
    let (mut field, order) = channel(0.01, 1.0);
    crate::edit::fill(
        &mut field,
        &asterune_core_types::terrain::shapes::Shape::Ball {
            center: Vec3::ZERO,
            radius: 2.5,
        },
        Some(TerrainMaterial::ROCK),
    );
    let river = settle(&field, &order);
    assert!(river.at(0.0, 0.0).is_none(), "the rock stands out of it");
    let aside = |z: f32| river.at(-2.5, z).unwrap().velocity.z;
    assert!(aside(3.0) > 0.05 && aside(-3.0) < -0.05);
}

#[test]
fn river_terminates_at_still_water() {
    let (field, order) = channel(0.02, 1.0);
    let level = -1.4;
    let sea = settle(
        &field,
        &WaterOrder::Lake {
            seed: Vec3::new(60.0, level, 0.0),
            reach: 200.0,
        },
    );
    let WaterOrder::River { points, speed, .. } = order else {
        unreachable!()
    };
    let river = settle(
        &field,
        &WaterOrder::River {
            points,
            speed,
            still: vec![Arc::new(sea)],
        },
    );
    assert!(river.at(90.0, 0.0).is_none(), "both at one place");
    assert!(river.at(-40.0, 0.0).unwrap().surface > 0.3);
    let heights: Vec<f32> = (-40..90)
        .map(|x| river.at(x as f32, 0.0).map_or(level, |at| at.surface))
        .collect();
    let step = heights
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max);
    assert!(step < 0.25, "{step}: {heights:?}");
}

#[test]
fn river_fills_rounded_bed_ends() {
    let field = land(64, |x, z| {
        let past = Vec2::new((x.abs() - 40.0).max(0.0), z).length();
        if past <= 6.0 { -1.0 } else { 1.0 }
    });
    let points: Arc<[RiverPoint]> = [-40.0, 0.0, 40.0]
        .map(|x| RiverPoint {
            position: Vec3::new(x, 0.0, 0.0),
            half_width: 6.0,
            depth: 1.0,
        })
        .into();
    let river = settle(&field, &river_along(points));
    for x in [-44.0, 44.0] {
        let end = river.at(x, 0.0).expect("water in the end of the bed");
        assert!((end.surface - 0.0).abs() < 0.3, "{x}: {end:?}");
    }
}

#[test]
fn river_generation_is_deterministic_for_fixed_terrain() {
    let (field, order) = channel(0.03, 1.0);
    assert_eq!(settle(&field, &order), settle(&field, &order));
}

#[test]
#[ignore = "a measurement"]
fn river_cost() {
    let field = land(512, |x, z| {
        let middle = (x * 0.01).sin() * 40.0;
        let out = (z - middle).abs();
        -x * 0.02 + if out < 8.0 { -1.5 } else { (out - 8.0) * 0.3 }
    });
    let points: Arc<[RiverPoint]> = (-50..=50)
        .map(|index| {
            let x = index as f32 * 10.0;
            RiverPoint {
                position: Vec3::new(x, -x * 0.02, (x * 0.01).sin() * 40.0),
                half_width: 8.0,
                depth: 1.5,
            }
        })
        .collect();
    let start = Instant::now();
    let river = settle(&field, &river_along(points));
    println!(
        "{:?}, {} blocks, {} KiB",
        start.elapsed(),
        river.blocks.len(),
        river.bytes() / 1024
    );
}

fn drop_river(bearing: f32) -> (TerrainField, WaterOrder, Vec2) {
    let along = Vec2::from_angle(bearing);
    let bed = move |x: f32, z: f32| {
        let at = Vec2::new(x, z);
        let way = at.dot(along);
        let floor = 8.0 - ((way + 2.5) / 5.0).clamp(0.0, 1.0) * 8.0 - way * 0.01;
        floor - 1.0 + ((at.dot(along.perp()).abs() - 5.0) * 1.5).clamp(0.0, 4.0)
    };
    let point = |way: f32, height: f32| RiverPoint {
        position: Vec3::new(along.x * way, height, along.y * way),
        half_width: 5.0,
        depth: 1.0,
    };
    let order = WaterOrder::River {
        points: Arc::from([
            point(-40.0, 8.4),
            point(-3.0, 8.0),
            point(3.0, 0.0),
            point(40.0, -0.4),
        ]),
        speed: 1.5,
        still: Vec::new(),
    };
    (land(64, bed), order, along)
}

#[test]
fn river_outflow_thins_before_termination() {
    let points = [-60.0, 0.0, 60.0].map(|x| RiverPoint {
        position: Vec3::new(x, 2.0, 0.0),
        half_width: 6.0,
        depth: 2.0,
    });
    let order = WaterOrder::River {
        points: Arc::from(points),
        speed: 3.0,
        still: Vec::new(),
    };
    let river = settle(&land(96, |_, _| 0.0), &order);
    let sample = |x: i32, z: i32| river.sample(IVec2::new(x, z));
    let mut edges = 0;
    for x in -30..=30 {
        for z in -40..=40 {
            let Some(here) = sample(x, z).filter(|_| sample(x, z + z.signum()).is_none()) else {
                continue;
            };
            edges += 1;
            let depth = here.surface - here.bed;
            assert!(depth < 0.12, "{depth} m deep where it ends at {x}, {z}");
        }
    }
    assert!(edges > 100, "{edges}");
}

#[test]
fn waterfall_detection_finds_landing_point() {
    for bearing in [0.0, 0.7] {
        let (field, order, along) = drop_river(bearing);
        let river = settle(&field, &order);
        let width: f32 = river.falls.iter().map(|fall| fall.half_width * 2.0).sum();
        assert!((6.0..14.0).contains(&width), "{:?}", river.falls);
        for fall in &river.falls {
            let foot = Vec2::new(fall.foot.x, fall.foot.z);
            assert!((1.0..7.0).contains(&foot.dot(along)), "{fall:?}");
            assert!(foot.dot(along.perp()).abs() < 6.0, "{fall:?}");
            assert!((6.0..9.5).contains(&fall.drop), "{fall:?}");
            assert!(Vec2::new(fall.down.x, fall.down.z).dot(along) > 0.9);
            assert!(fall.flow > 0.0);
        }
    }
}

#[test]
fn ray_hits_water_at_entry_point() {
    let lake = settle(
        &bowls(),
        &WaterOrder::Lake {
            seed: Vec3::new(-24.0, -4.0, 0.0),
            reach: 200.0,
        },
    );
    let down = lake.raycast(Vec3::new(-24.0, 12.0, 0.0), Vec3::NEG_Y, 100.0);
    assert!((down.expect("over the lake") - 16.0).abs() < 1e-3);
    assert_eq!(
        lake.raycast(Vec3::new(-24.0, 12.0, 0.0), Vec3::NEG_Y, 15.0),
        None,
        "out of reach"
    );
    assert_eq!(
        lake.raycast(Vec3::new(24.0, 12.0, 0.0), Vec3::NEG_Y, 100.0),
        None,
        "over the other bowl"
    );

    let (field, order) = channel(0.05, 1.5);
    let river = settle(&field, &order);
    let slant = Vec3::new(1.0, -1.0, 0.0).normalize();
    let from = Vec3::new(-20.0, 30.0, 0.0);
    let hit = from + slant * river.raycast(from, slant, 200.0).expect("into the river");
    let surface = river.at(hit.x, hit.z).expect("it is in the water").surface;
    assert!((hit.y - surface).abs() < 0.6, "{hit} over {surface}");
    let along = Vec3::new(0.0, -1.0, 0.02).normalize();
    assert_eq!(
        river.raycast(Vec3::new(0.0, 30.0, 30.0), along, 200.0),
        None,
        "past its banks"
    );
}
