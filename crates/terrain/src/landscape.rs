use std::sync::Arc;

use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::edit::Edited;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{
    BRICK_SAMPLES, BRICK_SIDE, Brick, GroundTraits, HEIGHT_LIMIT, HeightSample, HeightTile,
    KEEP_MATERIAL, OFFSET_CELL, OffsetSample, TILE_SIDE, Tile, TileKey,
};
use glam::{IVec2, IVec3, Vec3};
use rayon::prelude::*;

use crate::compose::{HeightSampler, PER_METRE};

pub fn flat(
    field: &mut TerrainField,
    min: IVec2,
    max: IVec2,
    height: f32,
    material: TerrainMaterial,
) -> Edited {
    lay(field, min, max, |_| HeightSample {
        height,
        surface: material.index(),
        under: material.index(),
        traits: GroundTraits::default(),
    })
}

pub fn lay_heights(
    field: &mut TerrainField,
    corner: IVec2,
    size: IVec2,
    heights: &[f32],
    material: TerrainMaterial,
) -> Edited {
    lay(field, corner, corner + size - 1, |at| {
        let at = at - corner;
        HeightSample {
            height: heights
                .get((at.y * size.x + at.x) as usize)
                .copied()
                .filter(|height| height.is_finite())
                .map_or(f32::NAN, |height| height.clamp(-HEIGHT_LIMIT, HEIGHT_LIMIT)),
            surface: material.index(),
            under: material.index(),
            traits: GroundTraits::default(),
        }
    })
}

pub fn heights(field: &TerrainField, corner: IVec2, size: IVec2) -> Vec<f32> {
    let mut stored = HeightSampler::stored(field);
    let size = size.max(IVec2::ZERO);
    (0..size.y)
        .flat_map(|z| (0..size.x).map(move |x| (corner + IVec2::new(x, z)) * PER_METRE))
        .map(|at| stored.height(at.x, at.y))
        .collect()
}

pub fn lay(
    field: &mut TerrainField,
    min: IVec2,
    max: IVec2,
    sample: impl Fn(IVec2) -> HeightSample + Sync,
) -> Edited {
    let mut edited = clear(field, min, max);
    if min.cmpgt(max).any() {
        return edited;
    }
    let side = IVec2::splat(TILE_SIDE);
    let (low, high) = (min.div_euclid(side), max.div_euclid(side));
    let tiles: Vec<IVec2> = (low.y..=high.y)
        .flat_map(|z| (low.x..=high.x).map(move |x| IVec2::new(x, z)))
        .collect();
    let shared = &*field;
    let written: Vec<(TileKey, Tile)> = tiles
        .into_par_iter()
        .map(|at| {
            let corner = at * TILE_SIDE;
            let from = (min - corner).max(IVec2::ZERO);
            let to = (max - corner).min(side - 1);
            let mut tile = shared
                .height_tile(at.x, at.y)
                .map_or_else(HeightTile::empty, |tile| (**tile).clone());
            for z in from.y..=to.y {
                for x in from.x..=to.x {
                    let column = corner + IVec2::new(x, z);
                    tile.set((z * TILE_SIDE + x) as usize, sample(column));
                }
            }
            tile.settle();
            (
                TileKey::Height { z: at.y, x: at.x },
                Tile::Height(Arc::new(tile)),
            )
        })
        .collect();
    let (from, to) = ((min - 2).as_vec2(), (max + 2).as_vec2());
    let area = (
        Vec3::new(from.x, f32::NEG_INFINITY, from.y),
        Vec3::new(to.x, f32::INFINITY, to.y),
    );
    for (key, tile) in written {
        if field.put(key, Some(tile), Some(area)) {
            edited.add(area.0, area.1);
        }
    }
    edited
}

pub fn clear(field: &mut TerrainField, min: IVec2, max: IVec2) -> Edited {
    let mut edited = Edited::default();
    let area = (
        Vec3::new(min.x as f32, f32::NEG_INFINITY, min.y as f32),
        Vec3::new(max.x as f32, f32::INFINITY, max.y as f32),
    );
    let keys: Vec<TileKey> = field
        .keys()
        .filter(|key| !matches!(key, TileKey::Height { .. }))
        .filter(|key| {
            let (low, high) = key.bounds();
            low.cmple(area.1).all() && high.cmpge(area.0).all()
        })
        .collect();
    for key in keys {
        let inside =
            |x: f32, z: f32| x >= area.0.x && x <= area.1.x && z >= area.0.z && z <= area.1.z;
        let tile = match (key, field.tile(&key)) {
            (TileKey::Offset { z, x }, Some(Tile::Offset(tile))) => {
                let mut tile = (*tile).clone();
                for index in 0..tile.offset.len() {
                    let at = index as i32;
                    let column =
                        IVec2::new(x, z) * TILE_SIDE + IVec2::new(at % TILE_SIDE, at / TILE_SIDE);
                    let column = column.as_vec2() * OFFSET_CELL;
                    if inside(column.x, column.y) {
                        tile.set(index, OffsetSample::NONE);
                    }
                }
                tile.settle();
                Tile::Offset(Arc::new(tile))
            }
            (TileKey::Brick { level, y, z, x, .. }, Some(Tile::Brick(brick))) => {
                let cell = asterune_core_types::terrain::tiles::BRICK_CELLS[level as usize];
                let corner = IVec3::new(x, y, z) * BRICK_SIDE;
                let mut brick = Brick::clone(&brick);
                for index in 0..BRICK_SAMPLES {
                    let at = index as i32;
                    let column = IVec2::new(corner.x, corner.z)
                        + IVec2::new(at % BRICK_SIDE, (at / BRICK_SIDE) % BRICK_SIDE);
                    let column = column.as_vec2() * cell;
                    if inside(column.x, column.y) {
                        brick.offset[index] = 0;
                        brick.material[index] = KEEP_MATERIAL;
                    }
                }
                Tile::Brick(brick.shared())
            }
            _ => continue,
        };
        if field.put(key, Some(tile), Some(area)) {
            edited.add(area.0, area.1);
        }
    }
    edited
}

#[cfg(test)]
mod tests {
    use asterune_core_types::terrain::shapes::Shape;
    use asterune_core_types::terrain::tiles::GroundTraits;

    use super::*;
    use crate::compose::tests::ground;
    use crate::edit::fill;
    use crate::query::surface_height;

    #[test]
    fn landscape_replacement_respects_box_bounds() {
        let mut field = ground(1, |_, _| 5.0);
        for x in [10.0, 40.0] {
            let center = Vec3::new(x, 5.0, 10.0);
            fill(
                &mut field,
                &Shape::Ball {
                    center,
                    radius: 3.0,
                },
                Some(TerrainMaterial::SLATE),
            );
        }
        let sample = |column: IVec2| HeightSample {
            height: column.x as f32 * 0.5,
            surface: 4,
            under: 4,
            traits: GroundTraits::default(),
        };
        let edited = lay(&mut field, IVec2::new(-20, -20), IVec2::new(20, 20), sample);
        assert!(edited.tiles > 0);
        let height = |x: f32, z: f32| surface_height(&field, x, z, 90.0, -90.0).unwrap();
        assert!((height(10.0, 10.0) - 5.0).abs() < 0.01, "its ball is gone");
        assert!((height(-10.0, 0.0) + 5.0).abs() < 0.01);
        assert!((height(40.0, 10.0) - 8.0).abs() < 0.03, "the other stays");
        assert_eq!(height(-40.0, 10.0), 5.0);
    }
}
