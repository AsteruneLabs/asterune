use std::hint::black_box;
use std::time::Instant;

use asterune_game_core::World;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::object::{
    BuiltinComponent, Curve, CurveTerrain, TerrainStamp, Water, WaterForm,
};
use asterune_game_core::instance::terrain::sculpt::{Brush, SculptOp};
use asterune_game_core::instance::terrain::shapes::Shape;
use asterune_game_core::instance::terrain::tiles::{
    GroundTraits, HeightSample, HeightTile, TILE_SAMPLES, TILE_SIDE, Tile, TileKey,
};
use asterune_game_core::instance::terrain::{TerrainField, TerrainMaterial};
use asterune_game_core::serialize::save_astx;
use asterune_game_core::terrain::edit::fill;
use asterune_game_core::terrain::noise::Noise;
use asterune_game_core::terrain::query;
use asterune_game_core::terrain::sculpt::sculpt;
use asterune_game_core::terrain::surface::{ChunkId, mesh_chunk};
use asterune_game_core::world_api::Object;
use glam::{Vec2, Vec3};
use rayon::prelude::*;

const SEA: f32 = 12.0;

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn time<T>(name: &str, count: usize, mut run: impl FnMut(usize) -> T) {
    let mut times: Vec<f64> = (0..count)
        .map(|at| {
            let started = Instant::now();
            black_box(run(at));
            ms(started)
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times[((count - 1) as f64 * share) as usize];
    println!(
        "{name:<44} p50 {:>9.4} ms   p95 {:>9.4} ms",
        at(0.5),
        at(0.95)
    );
}

fn height(noise: Noise, at: Vec2) -> f32 {
    let hills = noise.ridged2(at / 1400.0, 5) * 160.0;
    let swells = noise.layer(3).fbm2(at / 120.0, 4) * 8.0;
    hills + swells - 30.0
}

fn land(half: i32) -> TerrainField {
    let noise = Noise::new(7);
    let tiles = half / TILE_SIDE;
    let made: Vec<(TileKey, Tile)> = (-tiles..tiles)
        .flat_map(|z| (-tiles..tiles).map(move |x| (x, z)))
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|(tx, tz)| {
            let mut tile = HeightTile::empty();
            for index in 0..TILE_SAMPLES as i32 {
                let at = Vec2::new(
                    (tx * TILE_SIDE + index % TILE_SIDE) as f32,
                    (tz * TILE_SIDE + index / TILE_SIDE) as f32,
                );
                let sample = HeightSample {
                    height: height(noise, at),
                    surface: TerrainMaterial::GRASS.index(),
                    under: TerrainMaterial::ROCK.index(),
                    traits: GroundTraits::default(),
                };
                tile.set(index as usize, sample);
            }
            tile.settle();
            let key = TileKey::Height { z: tz, x: tx };
            (key, Tile::Height(std::sync::Arc::new(tile)))
        })
        .collect();
    let mut field = TerrainField::new();
    for (key, tile) in made {
        field.put(key, Some(tile), None);
    }
    field
}

fn course(noise: Noise, from: Vec2, length: f32, seed: f32) -> Vec<Vec3> {
    let mut at = from;
    let count = (length / 60.0) as usize + 1;
    (0..count)
        .map(|step| {
            let place = Vec3::new(at.x, height(noise, at), at.y);
            let turn = noise.perlin2(Vec2::new(step as f32 * 0.21, seed)) * 3.0 + seed;
            at += Vec2::from_angle(turn) * 60.0;
            place
        })
        .collect()
}

fn add(world: &mut World, at: Vec3, parts: Vec<BuiltinComponent>) -> InstanceId {
    let id = world.spawn(Object::empty().at(at));
    for part in parts {
        world.instances_mut().add_builtin(id, part).unwrap();
    }
    id
}

fn places(count: usize, half: f32, seed: u32) -> impl Iterator<Item = Vec2> {
    let noise = Noise::new(seed);
    let side = half * 1.7;
    (0..count as i32)
        .map(move |at| Vec2::new(noise.value2(at, 1) - 0.5, noise.value2(at, 2) - 0.5) * side)
}

fn build(half: i32, bodies: usize) -> World {
    let noise = Noise::new(7);
    let mut world = World::new();
    let started = Instant::now();
    world.terrain_mut().unwrap().field = land(half);
    println!("land laid in {:.0} ms", ms(started));
    let reach = half as f32;
    let over = |at: Vec2, up: f32| Vec3::new(at.x, height(noise, at) + up, at.y);
    let curve = |points| BuiltinComponent::Curve(Curve::through(points));
    for at in places(bodies * 4, reach, 11) {
        let stamp = TerrainStamp {
            size: Vec3::new(160.0, 24.0, 160.0),
            ..TerrainStamp::default()
        };
        let parts = vec![BuiltinComponent::TerrainStamp(stamp)];
        add(&mut world, over(at, 0.0), parts);
    }
    for (index, at) in places(bodies, reach, 12).enumerate() {
        let road = course(noise, at, 1200.0, index as f32);
        let shaped = BuiltinComponent::CurveTerrain(CurveTerrain::default());
        add(&mut world, Vec3::ZERO, vec![curve(road), shaped]);
    }
    for (index, at) in places(bodies, reach, 13).enumerate() {
        let river = Water {
            form: WaterForm::River,
            width: 12.0,
            depth: 2.0,
            ..Water::default()
        };
        let line = course(noise, at, 900.0, index as f32 + 0.5);
        let parts = vec![curve(line), BuiltinComponent::Water(river)];
        add(&mut world, Vec3::ZERO, parts);
    }
    for at in places(bodies, reach, 14) {
        let lake = Water {
            form: WaterForm::Lake,
            reach: 200.0,
            ..Water::default()
        };
        let parts = vec![BuiltinComponent::Water(lake)];
        add(&mut world, over(at, 3.0), parts);
    }
    let sea = Water {
        form: WaterForm::Sea,
        ..Water::default()
    };
    let parts = vec![BuiltinComponent::Water(sea)];
    add(&mut world, Vec3::new(0.0, SEA, 0.0), parts);
    world
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut number = |or: usize| args.next().and_then(|at| at.parse().ok()).unwrap_or(or);
    let side = number(8192);
    let bodies = number(40);
    let half = side as i32 / 2;
    println!("{side} m a side, {bodies} each of rivers, lakes and roads, 4 stamps to each");
    let mut world = build(half, bodies);
    if let Some(path) = std::env::args().nth(3) {
        let bytes = save_astx(world.instances()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        return println!("saved to {path}, for `play_place` to draw");
    }

    println!("-- loading");
    let started = Instant::now();
    let bytes = world.terrain().unwrap().field.to_bytes();
    println!(
        "{:<44} {:.0} ms, {} MB",
        "save",
        ms(started),
        bytes.len() >> 20
    );
    let started = Instant::now();
    let read = TerrainField::from_bytes(&bytes).unwrap();
    println!(
        "{:<44} {:.0} ms, {} MB in memory",
        "load",
        ms(started),
        read.bytes() >> 20
    );
    drop(read);
    let started = Instant::now();
    world.sync_ground_features();
    println!("{:<44} {:.1} ms", "lay the features", ms(started));
    let started = Instant::now();
    world.sync_waters(0.0, 0.0);
    println!("{:<44} {:.0} ms", "settle the water", ms(started));
    let blocks: usize = world
        .waters()
        .bodies()
        .map(|body| body.surface.blocks.len())
        .sum();
    println!("{:<44} {blocks} blocks", "");

    println!("-- a tick in which nothing changes");
    time("ground features", 200, |_| world.sync_ground_features());
    time("waters", 200, |at| {
        world.sync_waters(at as f64 / 60.0, 1.0 / 60.0);
    });

    println!("-- the field");
    let field = world.terrain().unwrap().field.clone();
    time("clone", 100, |_| field.clone());
    time("bounds", 20, |_| field.bounds());
    let spots: Vec<Vec2> = places(400, half as f32, 21).collect();
    let mut edited = field.clone();
    time("dig a 4 m hole", 100, |at| {
        let spot = spots[at];
        let center = Vec3::new(spot.x, height(Noise::new(7), spot), spot.y);
        let hole = Shape::Ball {
            center,
            radius: 4.0,
        };
        fill(&mut edited, &hole, None)
    });
    for spot in places(4000, half as f32, 5) {
        let center = Vec3::new(spot.x, height(Noise::new(7), spot), spot.y);
        let radius = 3.0;
        fill(&mut edited, &Shape::Ball { center, radius }, None);
    }
    let sent = edited.clone();
    let center = Vec3::new(0.0, height(Noise::new(7), Vec2::ZERO), 0.0);
    let radius = 4.0;
    fill(&mut edited, &Shape::Ball { center, radius }, None);
    time("clone, dug all over", 100, |_| edited.clone());
    time("tiles an edit changed", 100, |_| {
        edited.differing_tiles(&sent)
    });
    let keys = edited.differing_tiles(&field);
    time("4,000 digs for one who joins", 5, |_| {
        edited.encode_batches(&keys, 48 * 1024)
    });
    time("what Studio says of it", 20, |_| {
        (edited.tile_count(), edited.bytes(), edited.bounds())
    });
    time("Studio's map, 512 pixels", 5, |_| {
        let corner = Vec2::splat(-(half as f32));
        let pixel = half as f32 * 2.0 / 512.0;
        query::overview(&edited, corner, pixel, 512, 512)
    });
    time("height, dug all over", 400, |at| {
        query::surface_height(&edited, spots[at].x, spots[at].y, 400.0, -200.0)
    });
    let radius = 64.0;
    let mut wide = field.clone();
    time("add a ball of 128 m", 5, |at| {
        let spot = spots[at];
        let center = Vec3::new(spot.x, height(Noise::new(7), spot) + 20.0, spot.y);
        let rock = Some(TerrainMaterial::GRASS);
        fill(&mut wide, &Shape::Ball { center, radius }, rock)
    });
    drop((edited, sent));
    for (name, op) in [
        ("brush: add", SculptOp::Add),
        ("brush: subtract", SculptOp::Subtract),
        ("brush: grow", SculptOp::Grow),
        ("brush: smooth", SculptOp::Smooth),
        ("brush: paint", SculptOp::Paint),
    ] {
        for radius in [4.0, 16.0, 64.0] {
            wide = field.clone();
            time(&format!("{name}, {} m", radius * 2.0), 12, |at| {
                let spot = spots[at / 4];
                let center = Vec3::new(spot.x, height(Noise::new(7), spot), spot.y);
                let brush = Brush {
                    center: center + Vec3::X * (at % 4) as f32 * radius * 0.25,
                    radius,
                    strength: 0.5,
                    ..Brush::default()
                };
                sculpt(&mut wide, op, &brush)
            });
        }
    }
    drop(wide);

    println!("-- queries over the whole map");
    time("height", 400, |at| {
        query::surface_height(&field, spots[at].x, spots[at].y, 400.0, -200.0)
    });
    time("ray down 300 m", 400, |at| {
        let from = Vec3::new(spots[at].x, 250.0, spots[at].y);
        query::raycast(&field, from, Vec3::NEG_Y, 300.0)
    });
    time("ray 2 km near level", 200, |at| {
        let spot = spots[at];
        let from = Vec3::new(spot.x, height(Noise::new(7), spot) + 30.0, spot.y);
        let along = Vec2::from_angle(at as f32);
        query::raycast(&field, from, Vec3::new(along.x, -0.02, along.y), 2000.0)
    });
    let samples = 400;
    time("water at a point", samples, |at| {
        world.sample_water(Vec3::new(spots[at].x, SEA - 1.0, spots[at].y), 0.0)
    });

    println!("-- chunks where something shapes the ground");
    let roads: Vec<Vec2> = places(bodies, half as f32, 12).collect();
    for level in [0, 1, 3, 5] {
        time(&format!("mesh, level {level}"), bodies.max(8), |at| {
            let spot = roads[at % roads.len()];
            let point = Vec3::new(spot.x, height(Noise::new(7), spot), spot.y);
            let at = (point / ChunkId::size(level)).floor().as_ivec3();
            mesh_chunk(&field, ChunkId::new(level, at))
        });
    }

    println!("-- edits in a running world");
    time("dig, then the ground and water after it", 60, |at| {
        let spot = spots[at];
        let center = Vec3::new(spot.x, height(Noise::new(7), spot), spot.y);
        let hole = Shape::Ball {
            center,
            radius: 4.0,
        };
        fill(&mut world.terrain_mut().unwrap().field, &hole, None);
        world.sync_ground_features();
        world.sync_waters(1.0, 1.0 / 60.0);
        world
            .ground()
            .unwrap()
            .floors(spot.x, spot.y, -200.0, 400.0)
            .len()
    });
}
