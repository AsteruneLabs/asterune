use std::time::Instant;

use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::{World, serialize};
use serde::Serialize;

#[derive(Serialize)]
struct Report {
    instances: usize,
    rounds: usize,
    allocate_ms: f64,
    clone_ms: f64,
    graft_ms: f64,
    save_ms: f64,
    load_ms: f64,
    destroy_ms: f64,
    astx_bytes: usize,
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn time<T>(work: impl FnOnce() -> T) -> (f64, T) {
    let start = Instant::now();
    let value = work();
    (start.elapsed().as_secs_f64() * 1000.0, value)
}

fn build(count: usize) -> (World, InstanceId) {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let arena = world.instances_mut();
    let model = arena.allocate(ClassId::Object, "Level", InstanceComponent::None);
    arena.set_parent(model, Some(world_root)).unwrap();
    for index in 0..count {
        if index % 10 == 0 {
            let folder = world.instances_mut().allocate(
                ClassId::Folder,
                format!("Folder{index}"),
                InstanceComponent::None,
            );
            world
                .instances_mut()
                .set_parent(folder, Some(model))
                .unwrap();
        } else {
            let part = world.spawn(asterune_game_core::world_api::Object::block());
            world.instances_mut().set_parent(part, Some(model)).unwrap();
        }
    }
    world.instances_mut().drain_events();
    (world, model)
}

fn main() {
    let count = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_000usize);
    let rounds = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(9usize)
        .max(1);

    let (mut allocate, mut clone, mut graft, mut save, mut load, mut destroy) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let mut astx_bytes = 0;
    for _ in 0..rounds {
        let (elapsed, (mut world, model)) = time(|| build(count));
        allocate.push(elapsed);
        let arena = world.instances_mut();

        let (elapsed, copy) = time(|| arena.clone_subtree(model).unwrap());
        clone.push(elapsed);
        arena.destroy(copy).unwrap();
        arena.drain_events();
        arena.drain_events();

        let mut destination = InstanceArena::new();
        let root = destination.allocate(ClassId::Folder, "Root", InstanceComponent::None);
        let (elapsed, _) = time(|| destination.graft_subtree(arena, model, root).unwrap());
        graft.push(elapsed);

        let (elapsed, bytes) = time(|| serialize::save_astx(arena).unwrap());
        save.push(elapsed);
        astx_bytes = bytes.len();
        let (elapsed, loaded) = time(|| serialize::load_astx(&bytes).unwrap());
        load.push(elapsed);
        drop(loaded);

        let (elapsed, _) = time(|| {
            arena.destroy(model).unwrap();
            arena.drain_events();
            arena.drain_events();
        });
        destroy.push(elapsed);
        arena.check_invariants().unwrap();
    }
    let report = Report {
        instances: count,
        rounds,
        allocate_ms: median(allocate),
        clone_ms: median(clone),
        graft_ms: median(graft),
        save_ms: median(save),
        load_ms: median(load),
        destroy_ms: median(destroy),
        astx_bytes,
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
