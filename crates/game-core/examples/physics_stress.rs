use std::time::Instant;

use asterune_game_core::World;
use glam::Vec3;
use serde::Serialize;

#[derive(Serialize)]
struct Report {
    bodies: usize,
    frames: usize,
    physics_steps: usize,
    simulated_seconds: f64,
    setup_ms: f64,
    wall_ms: f64,
    frame_ms_mean: f64,
    frame_ms_p50: f64,
    frame_ms_p95: f64,
    frame_ms_p99: f64,
    frame_ms_max: f64,
    realtime_factor: f64,
    bodies_per_second: f64,
    finite_bodies: usize,
    sleeping_bodies: usize,
}

fn percentile(sorted: &[f64], percentile: f64) -> f64 {
    let index = ((sorted.len() - 1) as f64 * percentile).round() as usize;
    sorted[index]
}

fn main() {
    let bodies = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(1_000usize);
    let simulated_seconds = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(5.0f64);
    let setup_start = Instant::now();
    let mut world = World::new();
    world.add_floor();
    let width = (bodies as f64).cbrt().ceil() as usize;
    for index in 0..bodies {
        let x = index % width;
        let z = (index / width) % width;
        let y = index / (width * width);
        world.spawn(
            asterune_game_core::world_api::Object::block()
                .named(format!("StressBlock{index}"))
                .size(Vec3::splat(1.8))
                .at(Vec3::new(
                    (x as f32 - width as f32 * 0.5) * 1.9,
                    10.0 + y as f32 * 2.05,
                    (z as f32 - width as f32 * 0.5) * 1.9,
                ))
                .material(asterune_game_core::world_api::Material::from_index(
                    (index % 20) as u8,
                )),
        );
    }
    let setup_ms = setup_start.elapsed().as_secs_f64() * 1_000.0;

    let frames = (simulated_seconds * 60.0).round() as usize;
    let mut samples = Vec::with_capacity(frames);
    let wall_start = Instant::now();
    for _ in 0..frames {
        let start = Instant::now();
        world.step(1.0 / 60.0);
        samples.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    let wall_seconds = wall_start.elapsed().as_secs_f64();
    samples.sort_by(f64::total_cmp);
    let finite_bodies = world
        .objects()
        .filter(|(id, object)| {
            object
                .body
                .as_ref()
                .is_some_and(|body| body.linear_velocity.is_finite())
                && world
                    .world_pose(*id)
                    .is_some_and(|pose| pose.position.is_finite())
        })
        .count();
    let report = Report {
        bodies,
        frames,
        physics_steps: frames * 4,
        simulated_seconds,
        setup_ms,
        wall_ms: wall_seconds * 1_000.0,
        frame_ms_mean: samples.iter().sum::<f64>() / samples.len() as f64,
        frame_ms_p50: percentile(&samples, 0.50),
        frame_ms_p95: percentile(&samples, 0.95),
        frame_ms_p99: percentile(&samples, 0.99),
        frame_ms_max: *samples.last().unwrap(),
        realtime_factor: simulated_seconds / wall_seconds,
        bodies_per_second: bodies as f64 * simulated_seconds / wall_seconds,
        finite_bodies,
        sleeping_bodies: world.sleeping_body_count(),
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
