use std::sync::Arc;
use std::time::Instant;

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{
    GroundTraits, HeightSample, HeightTile, TILE_SAMPLES, TILE_SIDE, Tile, TileKey,
};
use asterune_terrain::noise::Noise;
use asterune_terrain::surface::{ChunkId, LEVELS, chunk_samples, mesh_chunk, surface_spans};
use glam::{IVec3, Vec2, Vec3};
use rayon::prelude::*;

const REACH: f32 = 48.0;

fn landscape(tiles: i32) -> TerrainField {
    let noise = Noise::new(7);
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
                tile.set(
                    index as usize,
                    HeightSample {
                        height: noise.ridged2(at / 900.0, 6) * 220.0
                            + noise.layer(3).fbm2(at / 90.0, 5) * 9.0,
                        surface: 2,
                        under: 8,
                        traits: GroundTraits::default(),
                    },
                );
            }
            tile.settle();
            (
                TileKey::Height { z: tz, x: tx },
                Tile::Height(Arc::new(tile)),
            )
        })
        .collect();
    let mut field = TerrainField::new();
    for (key, tile) in made {
        field.put(key, Some(tile), None);
    }
    field
}

fn chosen(field: &TerrainField, eye: Vec3, level: u8) -> Vec<ChunkId> {
    let size = ChunkId::size(level);
    let reach = REACH * (1 << level) as f32;
    let (low, high) = (
        ((eye - reach) / size).floor().as_ivec3(),
        ((eye + reach) / size).floor().as_ivec3(),
    );
    let away = |id: &ChunkId| {
        let (min, max) = id.bounds();
        eye.distance(eye.clamp(min, max))
    };
    let mut out = Vec::new();
    for z in low.z..=high.z {
        for x in low.x..=high.x {
            let min = Vec2::new(x as f32, z as f32) * size;
            for (bottom, top) in surface_spans(field, min, min + size) {
                let rows = (bottom / size).floor() as i32..=(top / size).floor() as i32;
                for y in *rows.start().max(&low.y)..=*rows.end().min(&high.y) {
                    let id = ChunkId::new(level, IVec3::new(x, y, z));
                    let finer = level > 0 && away(&id) < reach * 0.5;
                    if away(&id) < reach && !finer {
                        out.push(id);
                    }
                }
            }
        }
    }
    out
}

fn main() {
    let started = Instant::now();
    let field = landscape(32);
    println!(
        "4 km by 4 km: {:.0} MB kept, {:.1} MB saved, made in {:.1} s",
        field.bytes() as f64 / 1e6,
        field.to_bytes().len() as f64 / 1e6,
        started.elapsed().as_secs_f32()
    );
    let eye = Vec3::new(10.0, 120.0, 10.0);
    let mut total = (0, 0, 0);
    for level in 0..LEVELS {
        let started = Instant::now();
        let ids = chosen(&field, eye, level);
        let found = started.elapsed();
        let started = Instant::now();
        for id in ids.iter().take(200) {
            std::hint::black_box(chunk_samples(&field, *id));
        }
        let composed = started.elapsed().as_secs_f64() * 1e6 / ids.len().clamp(1, 200) as f64;
        let mut times: Vec<f64> = Vec::new();
        let mut meshes = Vec::new();
        for id in &ids {
            let started = Instant::now();
            meshes.push(mesh_chunk(&field, *id));
            times.push(started.elapsed().as_secs_f64() * 1e6);
        }
        times.sort_by(f64::total_cmp);
        let triangles: usize = meshes.iter().map(|mesh| mesh.indices.len() / 3).sum();
        let vertices: usize = meshes.iter().map(|mesh| mesh.vertices.len()).sum();
        total = (
            total.0 + ids.len(),
            total.1 + triangles,
            total.2 + vertices * 20 + triangles * 6,
        );
        println!(
            "level {level} ({:>5} m cells): {:>4} chunks found in {:>6.2} ms, compose {:>4.0} us, \
             mesh p50 {:>4.0} us, max {:>5.0} us, {:>7} triangles",
            ChunkId::cell(level),
            ids.len(),
            found.as_secs_f64() * 1e3,
            composed,
            times.get(times.len() / 2).copied().unwrap_or(0.0),
            times.last().copied().unwrap_or(0.0),
            triangles
        );
    }
    println!(
        "all: {} chunks, {} triangles, {:.1} MB",
        total.0,
        total.1,
        total.2 as f64 / 1e6
    );
}
