use std::time::Instant;

use asterune_game_core::instance::ecs::{ComponentDef, FieldDef, FieldValue, Query};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::{World, serialize};
use serde::Serialize;

#[derive(Serialize)]
struct Report {
    instances: usize,
    rounds: usize,
    query_iterate_ms: f64,
    query_iterate_by_slice_ms: f64,
    query_rebuild_ms: f64,
    query_write_pass_ms: f64,
    snapshot_plain_save_ms: f64,
    snapshot_components_save_ms: f64,
    snapshot_plain_load_ms: f64,
    snapshot_components_load_ms: f64,
    snapshot_plain_bytes: usize,
    snapshot_components_bytes: usize,
    snapshot_time_ratio: f64,
    snapshot_bytes_ratio: f64,
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn millis(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn health() -> ComponentDef {
    ComponentDef::new("Vitality")
        .field(FieldDef::number("Current", 100.0).min(0.0))
        .field(FieldDef::number("Max", 100.0).min(1.0))
        .field(FieldDef::number("Regen", 0.0))
}

fn regen() -> ComponentDef {
    ComponentDef::new("Regen").field(FieldDef::number("Rate", 1.5))
}

fn query_arena(count: usize) -> InstanceArena {
    let mut arena = InstanceArena::new();
    let health = arena.define_component(health()).unwrap().0;
    let regen = arena.define_component(regen()).unwrap().0;
    let root = arena.allocate(ClassId::Folder, "Root", InstanceComponent::None);
    for index in 0..count * 2 {
        let id = arena.allocate(ClassId::Folder, "Npc", InstanceComponent::None);
        arena.set_parent(id, Some(root)).unwrap();
        if index % 2 == 0 {
            arena
                .add_component(
                    id,
                    health,
                    &[("Current", FieldValue::Float(index as f64 % 100.0))],
                )
                .unwrap();
            arena.add_component(id, regen, &[]).unwrap();
        }
    }
    arena.drain_events();
    arena
}

fn place(count: usize, with_components: bool) -> World {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let key = with_components.then(|| world.instances_mut().define_component(health()).unwrap().0);
    for index in 0..count {
        let part = world.spawn(asterune_game_core::world_api::Object::block());
        let arena = world.instances_mut();
        arena.set_parent(part, Some(world_root)).unwrap();
        if let Some(key) = key {
            arena
                .add_component(
                    part,
                    key,
                    &[("Current", FieldValue::Float((index % 100) as f64))],
                )
                .unwrap();
        }
    }
    world.instances_mut().drain_events();
    world
}

fn main() {
    let count = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000usize);
    let rounds = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(51usize)
        .max(1);

    let mut arena = query_arena(count);
    let health_key = arena.component_key("Vitality").unwrap();
    let regen_key = arena.component_key("Regen").unwrap();
    let mut query = Query::new([health_key, regen_key]);
    assert_eq!(query.count(&arena).unwrap(), count);

    let (mut iterate, mut by_slice, mut rebuild, mut write) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut checksum = 0.0;
    for _ in 0..rounds {
        let start = Instant::now();
        for row in query.iter(&arena).unwrap() {
            checksum += row.number(0, 0).unwrap() + row.number(1, 0).unwrap();
        }
        iterate.push(millis(start));

        let start = Instant::now();
        let components = arena.components();
        let current = components
            .column(health_key, 0)
            .unwrap()
            .as_numbers()
            .unwrap();
        let rate = components
            .column(regen_key, 0)
            .unwrap()
            .as_numbers()
            .unwrap();
        for row in query.iter(&arena).unwrap() {
            checksum += current[row.row(0)] + rate[row.row(1)];
        }
        by_slice.push(millis(start));

        let start = Instant::now();
        let mut fresh = Query::new([health_key, regen_key]);
        for row in fresh.iter(&arena).unwrap() {
            checksum += row.number(0, 0).unwrap();
        }
        rebuild.push(millis(start));

        let start = Instant::now();
        let updates: Vec<(InstanceId, f64)> = query
            .iter(&arena)
            .unwrap()
            .map(|row| {
                let current = row.number(0, 0).unwrap();
                let rate = row.number(1, 0).unwrap();
                (row.id, (current + rate / 60.0).min(100.0))
            })
            .collect();
        for (id, value) in updates {
            arena
                .set_component_field(id, health_key, 0, FieldValue::Float(value))
                .unwrap();
        }
        write.push(millis(start));
    }

    let (mut plain_save, mut plain_load, mut component_save, mut component_load) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let plain = place(count, false);
    let with = place(count, true);
    let mut plain_bytes = 0;
    let mut component_bytes = 0;
    for _ in 0..rounds.min(21) {
        for (world, save, load, bytes) in [
            (&plain, &mut plain_save, &mut plain_load, &mut plain_bytes),
            (
                &with,
                &mut component_save,
                &mut component_load,
                &mut component_bytes,
            ),
        ] {
            let start = Instant::now();
            let snapshot = serialize::save_astx(world.instances()).unwrap();
            save.push(millis(start));
            *bytes = snapshot.len();
            let start = Instant::now();
            let restored = serialize::load_astx(&snapshot).unwrap();
            load.push(millis(start));
            assert_eq!(restored.len(), world.instances().len());
        }
    }
    let plain_time = median(plain_save.clone()) + median(plain_load.clone());
    let component_time = median(component_save.clone()) + median(component_load.clone());
    let report = Report {
        instances: count,
        rounds,
        query_iterate_ms: median(iterate),
        query_iterate_by_slice_ms: median(by_slice),
        query_rebuild_ms: median(rebuild),
        query_write_pass_ms: median(write),
        snapshot_plain_save_ms: median(plain_save),
        snapshot_components_save_ms: median(component_save),
        snapshot_plain_load_ms: median(plain_load),
        snapshot_components_load_ms: median(component_load),
        snapshot_plain_bytes: plain_bytes,
        snapshot_components_bytes: component_bytes,
        snapshot_time_ratio: component_time / plain_time,
        snapshot_bytes_ratio: component_bytes as f64 / plain_bytes as f64,
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    eprintln!("checksum {checksum}");
}
