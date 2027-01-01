use std::sync::Arc;
use std::time::Instant;

use asterune_core_types::terrain::TerrainField;
use asterune_core_types::terrain::shapes::Shape;
use asterune_core_types::terrain::tiles::{HeightSample, HeightTile, TILE_SIDE, Tile, TileKey};
use asterune_core_types::terrain::water::{RiverPoint, WaterOrder};
use asterune_terrain::{edit, water};
use glam::{IVec2, Vec3};

fn height(x: f32, z: f32) -> f32 {
    let bumps = (x * 0.11).sin() * (z * 0.07).cos() * 0.6;
    let valley = 60.0 - z * 0.02 + (x.abs() * 0.12).powi(2).min(30.0);
    let away = glam::Vec2::new(x - 520.0, z).length();
    valley + bumps - 60.0 * (1.0 - away / 440.0).max(0.0)
}

fn main() {
    let side: i32 = std::env::args()
        .nth(1)
        .map_or(2048, |side| side.parse().expect("metres"));
    let half = side / 2 / TILE_SIDE;
    let mut field = TerrainField::new();
    for z in -half..half {
        for x in -half..half {
            let mut tile = HeightTile::empty();
            for index in 0..TILE_SIDE * TILE_SIDE {
                let at =
                    IVec2::new(x, z) * TILE_SIDE + IVec2::new(index % TILE_SIDE, index / TILE_SIDE);
                tile.set(
                    index as usize,
                    HeightSample {
                        height: height(at.x as f32, at.y as f32),
                        ..HeightSample::NONE
                    },
                );
            }
            tile.settle();
            field.put(
                TileKey::Height { z, x },
                Some(Tile::Height(Arc::new(tile))),
                None,
            );
        }
    }
    let time = |name: &str, order: &WaterOrder| {
        let begun = Instant::now();
        let made = Arc::new(water::settle(&field, order));
        println!(
            "{name:<40} {:>9.2} ms, {} blocks",
            begun.elapsed().as_secs_f64() * 1e3,
            made.blocks.len()
        );
        made
    };
    let river = |length: i32| {
        let points = (0..=length / 4).map(|at| {
            let z = (at * 4 - length / 2) as f32;
            RiverPoint {
                position: Vec3::new(0.0, height(0.0, z) + 1.5, z),
                half_width: 7.0,
                depth: 2.0,
            }
        });
        WaterOrder::River {
            points: points.collect(),
            speed: 1.5,
            still: Vec::new(),
        }
    };
    time("river of 200 m", &river(200));
    let long = river(side - 200);
    let settled = time("river as long as the map", &long);
    let seed = Vec3::new(520.0, 72.0, 0.0);
    let lake = WaterOrder::Lake { seed, reach: 390.0 };
    let full = time("lake", &lake);
    time("sea", &WaterOrder::Sea { level: 45.0 });

    let run = |name: &str, order: &WaterOrder, settled: &Arc<_>, hole: Shape| {
        let mut live = water::enliven(&field, order, settled);
        let mut dug = field.clone();
        let reach = hole.bounds();
        edit::fill(&mut dug, &hole, None);
        let begun = Instant::now();
        live.disturb(&dug, &[reach], None);
        let disturbed = begun.elapsed().as_secs_f64() * 1e3;
        let mut ticks: Vec<f64> = (0..600)
            .map(|_| {
                let begun = Instant::now();
                live.step(&dug, 1.0 / 30.0);
                begun.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        ticks.sort_by(f64::total_cmp);
        println!(
            "{name:<40} {disturbed:.2} ms to take in, a tick p50 {:.3} ms, p95 {:.3} ms, {} blocks",
            ticks[300],
            ticks[570],
            live.running().blocks.len()
        );
    };
    let bank = Vec3::new(12.0, height(12.0, 0.0), 0.0);
    run(
        "river over its dug bank",
        &long,
        &settled,
        Shape::Capsule {
            from: bank - Vec3::X * 8.0 - Vec3::Y * 2.0,
            to: bank + Vec3::new(60.0, -4.0, 0.0),
            radius: 5.0,
        },
    );
    run(
        "lake let out",
        &lake,
        &full,
        Shape::Capsule {
            from: seed - Vec3::Y * 3.0,
            to: seed + Vec3::new(-510.0, -8.0, 0.0),
            radius: 7.0,
        },
    );
}
