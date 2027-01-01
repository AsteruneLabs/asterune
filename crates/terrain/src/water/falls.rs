use asterune_core_types::terrain::water::{WATER_BLOCK, WaterFall, WaterSurface};
use glam::{IVec2, Vec2, Vec3};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

const STEEP: f32 = 0.8;
const LEAST_DROP: f32 = 1.0;
const WIDEST: f32 = 8.0;

struct Place {
    at: Vec2,
    surface: f32,
    flow: f32,
}

pub(super) fn find(water: &WaterSurface) -> Vec<WaterFall> {
    let corners: Vec<IVec2> = water.blocks.keys().copied().collect();
    let steep: FxHashMap<IVec2, Vec2> = corners
        .into_par_iter()
        .with_min_len(16)
        .flat_map_iter(|corner| steep_in(water, corner))
        .collect();
    let mut left: Vec<IVec2> = steep.keys().copied().collect();
    left.sort_unstable_by_key(|at| (at.y, at.x));
    let mut seen = FxHashSet::default();
    let mut falls = Vec::new();
    for start in left {
        if !seen.insert(start) {
            continue;
        }
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        let mut feet = Vec::new();
        let mut down = Vec2::ZERO;
        let mut next = vec![start];
        while let Some(at) = next.pop() {
            let Some(point) = water.sample(at) else {
                continue;
            };
            low = low.min(point.surface);
            high = high.max(point.surface);
            down += steep[&at];
            let lands = at + steep[&at].round().as_ivec2();
            if let Some(foot) = water.sample(lands).filter(|_| !steep.contains_key(&lands)) {
                low = low.min(foot.surface);
                feet.push(Place {
                    at: lands.as_vec2() * water.cell,
                    surface: foot.surface,
                    flow: (point.surface - point.bed) * point.velocity.length() * water.cell,
                });
            }
            for y in -1..=1 {
                for x in -1..=1 {
                    let beside = at + IVec2::new(x, y);
                    if steep.contains_key(&beside) && seen.insert(beside) {
                        next.push(beside);
                    }
                }
            }
        }
        if high - low >= LEAST_DROP && !feet.is_empty() {
            land(&mut falls, feet, down.normalize_or(Vec2::X), high);
        }
    }
    falls
}

fn steep_in(water: &WaterSurface, corner: IVec2) -> Vec<(IVec2, Vec2)> {
    const SIDE: usize = WATER_BLOCK as usize;
    const WIDE: usize = SIDE + 2;
    let Some(block) = water.blocks.get(&corner) else {
        return Vec::new();
    };
    let mut heights = [f32::NAN; WIDE * WIDE];
    let rows = heights.as_chunks_mut::<WIDE>().0;
    for (row, out) in rows[1..=SIDE].iter_mut().enumerate() {
        for (cell, out) in out[1..=SIDE].iter_mut().enumerate() {
            let index = row * SIDE + cell;
            let top = match &block.flow {
                Some(flow) => flow.surface[index],
                None => water.level,
            };
            if top > block.bed[index] {
                *out = top;
            }
        }
    }
    let first = corner * WATER_BLOCK;
    let at = |x: i32, y: i32| ((y + 1) as usize) * WIDE + (x + 1) as usize;
    for along in 0..WATER_BLOCK {
        for (x, y) in [
            (along, -1),
            (along, WATER_BLOCK),
            (-1, along),
            (WATER_BLOCK, along),
        ] {
            if let Some(point) = water.sample(first + IVec2::new(x, y)) {
                heights[at(x, y)] = point.surface;
            }
        }
    }
    let least = STEEP * water.cell;
    let mut steep = Vec::new();
    for y in 0..WATER_BLOCK {
        for x in 0..WATER_BLOCK {
            let here = heights[at(x, y)];
            if here.is_nan() {
                continue;
            }
            let along = |behind: f32, ahead: f32| match (behind.is_nan(), ahead.is_nan()) {
                (false, false) => (behind - ahead) * 0.5,
                (false, true) => behind - here,
                (true, false) => here - ahead,
                (true, true) => 0.0,
            };
            let down = Vec2::new(
                along(heights[at(x - 1, y)], heights[at(x + 1, y)]),
                along(heights[at(x, y - 1)], heights[at(x, y + 1)]),
            );
            if down.length() >= least {
                steep.push((first + IVec2::new(x, y), down.normalize()));
            }
        }
    }
    steep
}

fn land(falls: &mut Vec<WaterFall>, mut feet: Vec<Place>, down: Vec2, top: f32) {
    let across = down.perp();
    let along = |foot: &Place| foot.at.dot(across);
    feet.sort_by(|a, b| {
        along(a)
            .total_cmp(&along(b))
            .then(a.surface.total_cmp(&b.surface))
    });
    let (first, last) = (along(&feet[0]), along(&feet[feet.len() - 1]));
    let pieces = ((last - first) / WIDEST).ceil().max(1.0);
    let length = ((last - first) / pieces).max(1e-3);
    for piece in 0..pieces as i32 {
        let from = first + length * piece as f32;
        let within =
            |foot: &&Place| ((along(foot) - first) / length).min(pieces - 1.0) as i32 == piece;
        let here: Vec<&Place> = feet.iter().filter(within).collect();
        if here.is_empty() {
            continue;
        }
        let share = 1.0 / here.len() as f32;
        let middle = here.iter().map(|foot| foot.at).sum::<Vec2>() * share;
        let surface = here.iter().map(|foot| foot.surface).sum::<f32>() * share;
        let middle = middle + across * (from + length * 0.5 - middle.dot(across));
        falls.push(WaterFall {
            foot: Vec3::new(middle.x, surface, middle.y),
            down: Vec3::new(down.x, 0.0, down.y),
            half_width: length * 0.5,
            drop: top - surface,
            flow: here.iter().map(|foot| foot.flow).sum(),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use asterune_core_types::terrain::water::{WATER_BLOCK_SAMPLES, WaterBlock, WaterFlow};

    use super::*;

    #[test]
    fn block_step_produces_single_waterfall() {
        let block = |top: f32| {
            Arc::new(WaterBlock {
                bed: Box::new([0.0; WATER_BLOCK_SAMPLES]),
                flow: Some(WaterFlow {
                    surface: Box::new([top; WATER_BLOCK_SAMPLES]),
                    velocity: Box::new([[1.0, 0.0]; WATER_BLOCK_SAMPLES]),
                    foam: Box::new([0; WATER_BLOCK_SAMPLES]),
                }),
                shore: None,
            })
        };
        let mut water = WaterSurface::none(1.0);
        water.blocks.insert(IVec2::ZERO, block(5.0));
        water.blocks.insert(IVec2::X, block(2.0));
        let falls = find(&water);
        let width: f32 = falls.iter().map(|fall| fall.half_width * 2.0).sum();
        assert!((width - (WATER_BLOCK - 1) as f32).abs() < 1e-3, "{falls:?}");
        for fall in &falls {
            assert_eq!((fall.drop, fall.down), (3.0, Vec3::X));
            assert_eq!(fall.foot.x, (WATER_BLOCK + 1) as f32);
        }
        water.blocks.insert(IVec2::X, block(4.5));
        assert_eq!(find(&water), []);
    }
}
