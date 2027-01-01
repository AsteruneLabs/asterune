use std::hint::black_box;
use std::time::Instant;

use asterune_game_core::instance::terrain::TerrainField;
use asterune_game_core::instance::terrain::generate::GenerateOptions;
use asterune_game_core::instance::terrain::sculpt::{Brush, SculptOp};
use asterune_game_core::terrain::generate::generate;
use asterune_game_core::terrain::query;
use asterune_game_core::terrain::sculpt::sculpt;
use glam::{Vec2, Vec3};

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    rayon::ThreadPoolBuilder::new().build_global().unwrap();
    let mut field = TerrainField::new();
    let started = Instant::now();
    let made = generate(&mut field, &GenerateOptions::default());
    println!(
        "generate: {:.2} ms; {} tiles, {:.1} MiB",
        ms(started),
        made.tiles,
        field.bytes() as f64 / 1048576.0
    );
    let started = Instant::now();
    black_box(query::overview(&field, Vec2::splat(-256.0), 2.0, 256, 256));
    println!("overview 256 x 256: {:.2} ms", ms(started));
    for (op, radius) in [
        (SculptOp::Add, 4.0),
        (SculptOp::Grow, 16.0),
        (SculptOp::Add, 16.0),
        (SculptOp::Smooth, 32.0),
        (SculptOp::Paint, 64.0),
        (SculptOp::Add, 128.0),
        (SculptOp::Smooth, 128.0),
    ] {
        let mut edited = field.clone();
        let before = edited.clone();
        let mut times = Vec::new();
        let mut tiles = 0;
        for step in 0..100 {
            let x = step as f32 * 2.0 - 100.0;
            let y = query::surface_height(&field, x, 2.0, 200.0, -64.0).unwrap_or(24.0);
            let brush = Brush {
                center: Vec3::new(x, y, 2.0),
                radius,
                ..Brush::default()
            };
            let started = Instant::now();
            tiles += sculpt(&mut edited, op, &brush).tiles;
            times.push(ms(started));
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{} r{radius}: p50 {:.3} ms, p95 {:.3} ms; {tiles} tiles",
            op.name(),
            times[50],
            times[95]
        );
        black_box(before);
    }
}
