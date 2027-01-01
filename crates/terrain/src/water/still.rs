use std::sync::Arc;

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    WATER_BLOCK, WATER_BLOCK_SAMPLES, WaterBlock, WaterSurface,
};
use glam::{IVec2, Vec2, Vec3};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::{beds, lowest_under, open_at, stride_of};

const DEEPEST: f32 = 48.0;

pub(super) const SIDES: [IVec2; 4] = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];

struct Mask {
    open: [bool; WATER_BLOCK_SAMPLES],
    wet: [bool; WATER_BLOCK_SAMPLES],
}

struct Flood {
    blocks: FxHashMap<IVec2, Mask>,
    next: Vec<IVec2>,
}

impl Flood {
    fn spread(&mut self) {
        let side = IVec2::splat(WATER_BLOCK);
        let mut beyond = Vec::new();
        while let Some(at) = self.next.pop() {
            let Some(mask) = self.blocks.get_mut(&at.div_euclid(side)) else {
                beyond.push(at);
                continue;
            };
            let local = at.rem_euclid(side);
            let index = (local.y * WATER_BLOCK + local.x) as usize;
            if !mask.open[index] || mask.wet[index] {
                continue;
            }
            mask.wet[index] = true;
            self.next.extend(SIDES.map(|step| at + step));
        }
        self.next = beyond;
    }

    fn finish(
        self,
        field: &TerrainField,
        stride: i32,
        level: f32,
        all: bool,
    ) -> FxHashMap<IVec2, Arc<WaterBlock>> {
        let dry = Arc::new(WaterBlock {
            bed: Box::new([f32::INFINITY; WATER_BLOCK_SAMPLES]),
            flow: None,
            shore: None,
        });
        self.blocks
            .into_par_iter()
            .filter_map(|(at, mask)| {
                if !mask.wet.contains(&true) {
                    return all.then(|| (at, Arc::clone(&dry)));
                }
                let mut bed = beds(field, at, stride, level, DEEPEST);
                for (bed, wet) in bed.iter_mut().zip(mask.wet) {
                    if !wet {
                        *bed = f32::INFINITY;
                    }
                }
                Some((
                    at,
                    Arc::new(WaterBlock {
                        bed,
                        flow: None,
                        shore: None,
                    }),
                ))
            })
            .collect()
    }
}

pub(super) fn lake(field: &TerrainField, seed: Vec3, reach: f32) -> WaterSurface {
    let cell = if reach <= 400.0 { 1.0 } else { 2.0 };
    let stride = stride_of(cell);
    let level = seed.y;
    let middle = Vec2::new(seed.x, seed.z);
    let side = IVec2::splat(WATER_BLOCK);
    let block_of = |at: IVec2| at.div_euclid(side);
    let mask = |at: IVec2| {
        let mut open = open_at(field, at, stride, level);
        for (index, open) in open.iter_mut().enumerate() {
            let index = index as i32;
            let sample = at * WATER_BLOCK + IVec2::new(index % WATER_BLOCK, index / WATER_BLOCK);
            *open &= (sample.as_vec2() * cell).distance(middle) <= reach;
        }
        Mask {
            open,
            wet: [false; WATER_BLOCK_SAMPLES],
        }
    };
    let mut flood = Flood {
        blocks: FxHashMap::default(),
        next: vec![(middle / cell).round().as_ivec2()],
    };
    while !flood.next.is_empty() {
        let mut wanted: Vec<IVec2> = flood.next.iter().map(|at| block_of(*at)).collect();
        wanted.sort_unstable_by_key(|at| (at.y, at.x));
        wanted.dedup();
        let made: Vec<_> = wanted.into_par_iter().map(|at| (at, mask(at))).collect();
        flood.blocks.extend(made);
        flood.spread();
    }
    let mut blocks = flood.finish(field, stride, level, false);
    keep_to_ground(&mut blocks, field, stride, level);
    super::shore::time_waves(&mut blocks, field, stride, cell, level);
    bounded(cell, level, blocks)
}

fn keep_to_ground(
    blocks: &mut FxHashMap<IVec2, Arc<WaterBlock>>,
    field: &TerrainField,
    stride: i32,
    level: f32,
) {
    if field.bounds().is_none() {
        return;
    }
    let nothing = |bed: f32, deepest: f32| bed <= level - deepest + 1e-3;
    let bare: Vec<_> = blocks
        .par_iter()
        .filter(|(_, block)| block.bed.iter().any(|bed| nothing(*bed, DEEPEST)))
        .map(|(at, block)| {
            let lowest = lowest_under(field, *at, stride, level);
            let deepest = (level - lowest).max(DEEPEST) + 1.0;
            let whole = beds(field, *at, stride, level, deepest);
            let mut bed = block.bed.clone();
            for (bed, whole) in bed.iter_mut().zip(whole.iter()) {
                if nothing(*whole, deepest) {
                    *bed = f32::INFINITY;
                }
            }
            (*at, bed)
        })
        .collect();
    let wet = |bed: &[f32; WATER_BLOCK_SAMPLES]| bed.iter().any(|bed| bed.is_finite());
    if bare.len() == blocks.len() && !bare.iter().any(|(_, bed)| wet(bed)) {
        return;
    }
    for (at, bed) in bare {
        if wet(&bed) {
            blocks.insert(
                at,
                Arc::new(WaterBlock {
                    bed,
                    flow: None,
                    shore: None,
                }),
            );
        } else {
            blocks.remove(&at);
        }
    }
}

fn bounded(cell: f32, level: f32, blocks: FxHashMap<IVec2, Arc<WaterBlock>>) -> WaterSurface {
    let mut surface = WaterSurface {
        level,
        ..WaterSurface::none(cell)
    };
    let side = surface.block_side();
    for (at, block) in &blocks {
        let low = at.as_vec2() * side;
        let bottom = block.bed.iter().fold(level, |low, bed| low.min(*bed));
        surface.min = surface.min.min(Vec3::new(low.x, bottom, low.y));
        surface.max = surface
            .max
            .max(Vec3::new(low.x + side, level, low.y + side));
    }
    surface.blocks = blocks;
    surface
}

pub(super) fn sea(field: &TerrainField, level: f32) -> WaterSurface {
    const CLOSE: f32 = 1024.0;
    let everywhere = |cell: f32| WaterSurface {
        level,
        endless: true,
        min: Vec3::NEG_INFINITY,
        max: Vec3::new(f32::INFINITY, level, f32::INFINITY),
        ..WaterSurface::none(cell)
    };
    let Some((min, max)) = field.bounds() else {
        return everywhere(4.0);
    };
    let (min, max) = (Vec2::new(min.x, min.z), Vec2::new(max.x, max.z));
    let mut cell = 2.0;
    while (max - min).max_element() > CLOSE * cell {
        cell *= 2.0;
    }
    let stride = stride_of(cell);
    let side = WATER_BLOCK as f32 * cell;
    let low = (min / side).floor().as_ivec2() - 1;
    let high = (max / side).floor().as_ivec2() + 1;
    let places: Vec<IVec2> = (low.y..=high.y)
        .flat_map(|y| (low.x..=high.x).map(move |x| IVec2::new(x, y)))
        .collect();
    let blocks = places
        .into_par_iter()
        .map(|at| {
            let mask = Mask {
                open: open_at(field, at, stride, level),
                wet: [false; WATER_BLOCK_SAMPLES],
            };
            (at, mask)
        })
        .collect();
    let corner = low * WATER_BLOCK;
    let far = (high + 1) * WATER_BLOCK - 1;
    let mut flood = Flood {
        blocks,
        next: (corner.x..=far.x)
            .flat_map(|x| [IVec2::new(x, corner.y), IVec2::new(x, far.y)])
            .chain((corner.y..=far.y).flat_map(|y| [IVec2::new(corner.x, y), IVec2::new(far.x, y)]))
            .collect(),
    };
    flood.spread();
    let mut blocks = flood.finish(field, stride, level, true);
    super::shore::time_waves(&mut blocks, field, stride, cell, level);
    WaterSurface {
        blocks,
        ..everywhere(cell)
    }
}
