use std::sync::Arc;

use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::edit::Edited;
use asterune_core_types::terrain::features::FeatureKind;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::region::TerrainRegion;
use asterune_core_types::terrain::shapes::Shape;
use asterune_core_types::terrain::tiles::{
    BRICK_BANDS, BRICK_CELLS, BRICK_LEVELS, BRICK_SAMPLES, BRICK_SIDE, Brick, HEIGHT_CELL,
    KEEP_MATERIAL, Layer, OFFSET_CELL, TILE_SAMPLES, TILE_SIDE, Tile, TileKey,
};
use glam::{IVec2, IVec3, Vec3};
use rayon::prelude::*;

use crate::compose::{HeightSampler, Materials, PER_METRE, Samples, compose};

mod stack;

use stack::{Stacks, Written};

pub struct Here<'s> {
    pub point: Vec3,
    pub distance: f32,
    pub laid: u8,
    pub solid: f32,
    pub cell: f32,
    around: Option<&'s Samples>,
    at: IVec3,
}

impl Here<'_> {
    pub fn beside(&self, by: IVec3) -> f32 {
        self.around.map_or(self.distance, |samples| {
            let at = (self.at + by).clamp(IVec3::ZERO, samples.size - 1);
            samples.get(at)
        })
    }
}

type Solid<'a> = &'a (dyn Fn(Vec3, f32, &mut [f32]) + Sync);

pub struct Reshape<'a, D, M> {
    pub min: Vec3,
    pub max: Vec3,
    pub level: usize,
    pub margin: f32,
    pub touches: &'a (dyn Fn(Vec3, f32) -> Touch + Sync),
    pub solid: Option<Solid<'a>>,
    pub idle: Idle,
    pub distance: D,
    pub material: M,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Touch {
    Nothing,
    Some,
    Same,
}

impl Touch {
    pub fn of_form(edge: f32, radius: f32, band: f32) -> Self {
        if edge - band > radius {
            Self::Nothing
        } else if edge + radius < -band {
            Self::Same
        } else {
            Self::Some
        }
    }
}

#[inline(always)]
pub(crate) fn told(distance: f32, band: f32) -> f32 {
    distance.max(-band).min(band)
}

#[derive(Clone, Copy)]
pub struct Idle {
    pub ground: Left,
    pub air: Left,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Left {
    None,
    All,
    Of(u8),
}

impl Left {
    fn has(self, laid: u8) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Of(material) => laid == material,
        }
    }
}

impl Idle {
    pub const NONE: Self = Self {
        ground: Left::None,
        air: Left::None,
    };

    fn leaves(&self, distance: f32, laid: u8, band: f32) -> bool {
        distance <= -band && self.ground.has(laid) || distance >= band && self.air.has(laid)
    }

    fn leaves_all(&self, distances: &[f32], laid: &[u8], band: f32) -> bool {
        let all = |left: Left, deep: fn(f32, f32) -> bool| {
            left != Left::None
                && distances.iter().fold(true, |all, at| all & deep(*at, band))
                && match left {
                    Left::Of(material) => laid.iter().fold(true, |all, at| all & (*at == material)),
                    _ => true,
                }
        };
        all(self.ground, |distance, band| distance <= -band)
            || all(self.air, |distance, band| distance >= band)
    }
}

pub fn level_for(size: f32) -> usize {
    match size {
        size if size <= 10.0 => 0,
        size if size <= 32.0 => 1,
        _ => 2,
    }
}

pub fn layer_for(field: &TerrainField, min: Vec3, max: Vec3) -> Layer {
    let feature = field.features().over(min, max).iter().any(|feature| {
        let (low, high) = feature.bounds();
        !matches!(feature.kind, FeatureKind::Stamp(_))
            && low.cmple(max).all()
            && high.cmpge(min).all()
    });
    let mut over = false;
    field.each_brick_in(min, max, |layer, _, _, _| over |= layer == Layer::Over);
    if feature || over {
        Layer::Over
    } else {
        Layer::Under
    }
}

const REACH: f32 = 32_768.0;

pub fn reshape<D, M>(field: &mut TerrainField, edit: &Reshape<'_, D, M>) -> Edited
where
    D: Fn(&Here) -> f32 + Copy + Sync,
    M: Fn(&Here, f32) -> u8 + Copy + Sync,
{
    let min = edit.min.max(Vec3::splat(-REACH));
    let max = edit.max.min(Vec3::splat(REACH));
    let mut edited = Edited::default();
    if !min.is_finite() || !max.is_finite() || min.cmpgt(max).any() {
        return edited;
    }
    let layer = layer_for(field, min, max);
    let before = field.clone();
    for level in (0..=edit.level.min(BRICK_LEVELS - 1)).rev() {
        let side = BRICK_SIDE as f32 * BRICK_CELLS[level];
        let mut keys: Vec<IVec3> = Vec::new();
        let mut others: Vec<(Vec3, Vec3)> = Vec::new();
        let coarsest = BRICK_CELLS[BRICK_LEVELS - 1];
        let (low, high) = (min - coarsest, max + coarsest);
        let mut other = |level: usize, at: IVec3| {
            let side = BRICK_SIDE as f32 * BRICK_CELLS[level];
            let low = at.as_vec3() * side;
            others.push((low - coarsest, low + side + coarsest));
        };
        before.each_brick_in(low, high, |of, finer, at, _| {
            if (of, finer) != (layer, level) {
                other(finer, at);
            } else if level != edit.level {
                keys.push(at);
            }
        });
        if level == edit.level {
            let low = (min / side).floor().as_ivec3();
            let high = (max / side).floor().as_ivec3();
            keys = (low.z..=high.z)
                .flat_map(|z| (low.x..=high.x).map(move |x| (z, x)))
                .flat_map(|(z, x)| (low.y..=high.y).map(move |y| IVec3::new(x, y, z)))
                .collect();
        } else {
            keys.sort_unstable_by_key(|at| (at.z, at.x, at.y));
            field.each_brick_in(low, high, |of, finer, at, _| {
                if (of, finer) != (layer, level) {
                    other(finer, at);
                }
            });
        }
        let stacks: Vec<&[IVec3]> = keys.chunk_by(|a, b| (a.z, a.x) == (b.z, b.x)).collect();
        let shaping = Stacks {
            before: &before,
            under: &*field,
            others: &others,
            edit,
            min,
            max,
            layer,
            level,
        };
        let written: Vec<Written> = stacks
            .into_par_iter()
            .with_max_len(1)
            .flat_map_iter(|stack| shaping.shape(stack))
            .collect();
        for Written {
            at,
            brick,
            low,
            high,
        } in written
        {
            let key = TileKey::brick(layer, level, at);
            if field.put(key, Some(Tile::Brick(brick)), Some((low, high))) {
                edited.add(low, high);
            }
        }
    }
    edited
}

pub fn fill(field: &mut TerrainField, shape: &Shape, material: Option<TerrainMaterial>) -> Edited {
    let material = material.map(TerrainMaterial::index);
    let (mut min, mut max) = shape.bounds();
    let size = max - min;
    if !size.is_finite() || size.min_element() <= 0.0 {
        return Edited::default();
    }
    let mut level = level_for(size.min_element() * 2.0);
    let samples = |level: usize| {
        let cells = size / BRICK_CELLS[level] + 2.0;
        cells.x * cells.y * cells.z
    };
    while level + 1 < BRICK_LEVELS && samples(level) > 2.4e7 {
        level += 1;
    }
    let cell = BRICK_CELLS[level];
    if material.is_none() && field.features().is_empty() {
        let Some((low, high)) = field.bounds() else {
            return Edited::default();
        };
        let floor = if field.has_heights() { min.y } else { low.y };
        (min, max) = (min.max(low.with_y(floor)), max.min(high));
    }
    let reach = Vec3::splat(BRICK_BANDS[level] + cell);
    let (lays, laid) = (material.is_some(), material.unwrap_or(KEEP_MATERIAL));
    reshape(
        field,
        &Reshape {
            min: min - reach,
            max: max + reach,
            level,
            margin: 0.0,
            touches: &|middle, radius| {
                Touch::of_form(shape.distance(middle), radius, BRICK_BANDS[level])
            },
            idle: match material {
                Some(material) => Idle {
                    ground: Left::Of(material),
                    air: Left::None,
                },
                None => Idle {
                    ground: Left::None,
                    air: Left::All,
                },
            },
            solid: Some(&|from, step, out| {
                for (index, out) in out.iter_mut().enumerate() {
                    *out = shape.distance(from + Vec3::X * (index as f32 * step));
                }
            }),
            distance: move |here: &Here| {
                if lays {
                    here.distance.min(here.solid)
                } else {
                    here.distance.max(-here.solid)
                }
            },
            material: move |here: &Here, _| {
                let inside = here.solid < here.cell * 1.75;
                if lays & inside { laid } else { here.laid }
            },
        },
    )
}

pub fn replace_material(
    field: &mut TerrainField,
    min: Vec3,
    max: Vec3,
    from: TerrainMaterial,
    to: TerrainMaterial,
) -> Edited {
    let mut edited = Edited::default();
    let (from, to) = (from.index(), to.index());
    if from == to || min.is_nan() || max.is_nan() {
        return edited;
    }
    let keys: Vec<TileKey> = field
        .keys()
        .filter(|key| {
            let (low, high) = key.bounds();
            low.cmple(max).all() && high.cmpge(min).all()
        })
        .collect();
    let shared = &*field;
    let inside = |point: Vec3| point.cmpge(min).all() && point.cmple(max).all();
    let written: Vec<(TileKey, Tile)> = keys
        .into_par_iter()
        .filter_map(|key| {
            let mut heights = HeightSampler::new(shared);
            let mut on_ground = |x: i32, z: i32, index: usize, cell: f32| {
                let at = IVec2::new(x, z) * TILE_SIDE
                    + IVec2::new(index as i32 % TILE_SIDE, index as i32 / TILE_SIDE);
                let at = at.as_vec2() * cell;
                Vec3::new(at.x, heights.height_at(at.x, at.y), at.y)
            };
            let mut any = false;
            let mut turn = |material: &mut u8| {
                *material = to;
                any = true;
            };
            let tile = match (key, shared.tile(&key)?) {
                (TileKey::Height { z, x }, Tile::Height(tile)) => {
                    let mut tile = (*tile).clone();
                    for index in 0..TILE_SAMPLES {
                        if tile.surface[index] != from && tile.under[index] != from {
                            continue;
                        }
                        let ground = on_ground(x, z, index, HEIGHT_CELL);
                        if tile.surface[index] == from && inside(ground) {
                            turn(&mut tile.surface[index]);
                        }
                        if tile.under[index] == from && inside(ground.with_y(ground.y.min(max.y))) {
                            turn(&mut tile.under[index]);
                        }
                    }
                    tile.settle();
                    Tile::Height(Arc::new(tile))
                }
                (TileKey::Offset { z, x }, Tile::Offset(tile)) => {
                    let mut tile = (*tile).clone();
                    for index in 0..TILE_SAMPLES {
                        if tile.paint[index] == from && inside(on_ground(x, z, index, OFFSET_CELL))
                        {
                            turn(&mut tile.paint[index]);
                        }
                    }
                    tile.settle();
                    Tile::Offset(Arc::new(tile))
                }
                (TileKey::Brick { level, y, z, x, .. }, Tile::Brick(brick)) => {
                    let mut brick = Brick::clone(&brick);
                    for index in 0..BRICK_SAMPLES {
                        let at = index as i32;
                        let local = IVec3::new(
                            at % BRICK_SIDE,
                            at / (BRICK_SIDE * BRICK_SIDE),
                            at / BRICK_SIDE % BRICK_SIDE,
                        );
                        let place = (IVec3::new(x, y, z) * BRICK_SIDE + local).as_vec3()
                            * BRICK_CELLS[level as usize];
                        if brick.material[index] == from && inside(place) {
                            turn(&mut brick.material[index]);
                        }
                    }
                    Tile::Brick(brick.shared())
                }
                _ => return None,
            };
            any.then_some((key, tile))
        })
        .collect();
    for (key, tile) in written {
        let (low, high) = key.bounds();
        if field.put(key, Some(tile), Some((min, max))) {
            edited.add(low.max(min), high.min(max));
        }
    }
    edited
}

pub fn copy(field: &TerrainField, min: Vec3, max: Vec3) -> TerrainRegion {
    let span = (max - min).max(Vec3::ZERO);
    let mut level = 0;
    while level + 1 < BRICK_LEVELS && (span / BRICK_CELLS[level]).element_product() > 4.0e6 {
        level += 1;
    }
    let cell = BRICK_CELLS[level];
    let origin = (min / cell).round().as_ivec3();
    let size = (span / cell).round().as_ivec3() + 1;
    let stride = (cell * PER_METRE as f32) as i32;
    let samples = compose(field, origin * stride, size, stride);
    let mut materials = Materials::new(field, min, max);
    let band = BRICK_BANDS[level];
    let material = (0..samples.distance.len() as i32)
        .map(|index| {
            if samples.distance[index as usize].abs() > band {
                return KEEP_MATERIAL;
            }
            let at = IVec3::new(
                index % size.x,
                index / (size.x * size.z),
                (index / size.x) % size.z,
            );
            materials.at(samples.position(at), 0.0).material()
        })
        .collect();
    TerrainRegion {
        level,
        size,
        distance: samples.distance,
        material,
    }
}

pub fn paste(
    field: &mut TerrainField,
    region: &TerrainRegion,
    corner: Vec3,
    replace: bool,
) -> Edited {
    let cell = region.cell();
    let corner = (corner / cell).round() * cell;
    let place = |point: Vec3| region.index(((point - corner) / cell).round().as_ivec3());
    reshape(
        field,
        &Reshape {
            min: corner,
            max: corner + region.span(),
            level: region.level,
            margin: 0.0,
            touches: &|_, _| Touch::Some,
            solid: None,
            idle: Idle::NONE,
            distance: |here: &Here| {
                let copied = region.distance[place(here.point)];
                if replace {
                    copied
                } else {
                    here.distance.min(copied)
                }
            },
            material: |here: &Here, _| {
                let index = place(here.point);
                let solid = region.distance[index] < cell;
                let kept = region.material[index];
                if solid && kept != KEEP_MATERIAL {
                    kept
                } else {
                    here.laid
                }
            },
        },
    )
}

#[cfg(test)]
mod tests;
