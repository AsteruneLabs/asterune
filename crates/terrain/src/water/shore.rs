use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    FAR_FROM_SHORE, SHORE_SPEED, WATER_BLOCK, WATER_BLOCK_SAMPLES, WaterBlock,
};
use glam::IVec2;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::open_at;
use super::still::SIDES;

const GRAVITY: f32 = 9.81;
const DEEP: f32 = 8.0;

pub(super) fn time_waves(
    blocks: &mut FxHashMap<IVec2, Arc<WaterBlock>>,
    field: &TerrainField,
    stride: i32,
    cell: f32,
    level: f32,
) {
    let mut front = Front::new(blocks, cell, level);
    front.start(field, stride);
    front.run();
    let Front { places, times, .. } = front;
    for (at, times) in places.iter().zip(times.as_chunks().0) {
        if times.iter().any(|time| *time < FAR_FROM_SHORE)
            && let Some(block) = blocks.get_mut(at)
        {
            Arc::make_mut(block).shore = Some(Box::new(*times));
        }
    }
}

const NONE: u32 = u32::MAX;

struct Front {
    cell: f32,
    level: f32,
    places: Vec<IVec2>,
    beside: Vec<[u32; 4]>,
    depths: Vec<f32>,
    slow: Vec<f32>,
    times: Vec<f32>,
    next: BinaryHeap<Reverse<u64>>,
}

impl Front {
    fn new(blocks: &FxHashMap<IVec2, Arc<WaterBlock>>, cell: f32, level: f32) -> Self {
        let mut places: Vec<IVec2> = blocks.keys().copied().collect();
        places.sort_unstable_by_key(|at| (at.y, at.x));
        let numbers = places.iter().zip(0..);
        let numbers: FxHashMap<IVec2, u32> = numbers.map(|(at, number)| (*at, number)).collect();
        let number = |at: IVec2| numbers.get(&at).copied().unwrap_or(NONE);
        let depths: Vec<f32> = places
            .iter()
            .flat_map(|at| blocks[at].bed.iter())
            .map(|bed| if bed.is_finite() { level - bed } else { -1.0 })
            .collect();
        Self {
            cell,
            level,
            beside: places
                .iter()
                .map(|at| SIDES.map(|side| number(*at + side)))
                .collect(),
            slow: depths.iter().map(|depth| slowness(*depth)).collect(),
            times: vec![FAR_FROM_SHORE; depths.len()],
            depths,
            places,
            next: BinaryHeap::new(),
        }
    }

    fn step(&self, at: u32, side: usize) -> Option<u32> {
        const LAST: u32 = WATER_BLOCK as u32 - 1;
        const ROW: u32 = WATER_BLOCK as u32;
        let local = at % WATER_BLOCK_SAMPLES as u32;
        let (x, y) = (local % ROW, local / ROW);
        let (on, past, back) = match side {
            0 => (1, x == LAST, 0u32.wrapping_sub(LAST)),
            1 => (0u32.wrapping_sub(1), x == 0, LAST),
            2 => (ROW, y == LAST, 0u32.wrapping_sub(LAST * ROW)),
            _ => (0u32.wrapping_sub(ROW), y == 0, LAST * ROW),
        };
        if !past {
            return Some(at.wrapping_add(on));
        }
        let next = self.beside[at as usize / WATER_BLOCK_SAMPLES][side];
        (next != NONE).then(|| next * WATER_BLOCK_SAMPLES as u32 + local.wrapping_add(back))
    }

    fn depth(&self, at: Option<u32>) -> Option<f32> {
        let depth = self.depths[at? as usize];
        (depth >= 0.0).then_some(depth)
    }

    fn time(&self, at: Option<u32>) -> f32 {
        at.map_or(FAR_FROM_SHORE, |at| self.times[at as usize])
    }

    fn arrive(&mut self, at: u32, time: f32) {
        if time < self.times[at as usize] {
            self.times[at as usize] = time;
            let next = u64::from(time.to_bits()) << 32 | u64::from(at);
            self.next.push(Reverse(next));
        }
    }

    fn start(&mut self, field: &TerrainField, stride: i32) {
        let side = IVec2::splat(WATER_BLOCK);
        let mut ends = Vec::new();
        for at in 0..self.depths.len() as u32 {
            let Some(depth) = self.depth(Some(at)) else {
                continue;
            };
            for (number, step) in SIDES.into_iter().enumerate() {
                if self.depth(self.step(at, number)).is_none() {
                    let local = (at as usize % WATER_BLOCK_SAMPLES) as i32;
                    let local = IVec2::new(local % WATER_BLOCK, local / WATER_BLOCK) + step;
                    let place = self.places[at as usize / WATER_BLOCK_SAMPLES];
                    let ashore = local.rem_euclid(side);
                    ends.push((
                        at,
                        number,
                        depth,
                        place + local.div_euclid(side),
                        (ashore.y * WATER_BLOCK + ashore.x) as usize,
                    ));
                }
            }
        }
        let mut beside: Vec<IVec2> = ends.iter().map(|(.., block, _)| *block).collect();
        beside.sort_unstable_by_key(|at| (at.y, at.x));
        beside.dedup();
        let level = self.level;
        let open: FxHashMap<_, _> = beside
            .into_par_iter()
            .map(|at| (at, open_at(field, at, stride, level)))
            .collect();
        for (at, side, depth, block, ashore) in ends {
            if open[&block][ashore] {
                continue;
            }
            let behind = self.depth(self.step(at, side ^ 1));
            let rise = behind.map_or(0.0, |behind| behind - depth);
            let away = (depth / rise.max(1e-3)).clamp(0.0, 1.0);
            self.arrive(
                at,
                away * self.cell * 0.5 * (slowness(0.0) + slowness(depth)),
            );
        }
    }

    fn run(&mut self) {
        while let Some(Reverse(next)) = self.next.pop() {
            let at = next as u32;
            if f32::from_bits((next >> 32) as u32) > self.times[at as usize] {
                continue;
            }
            for side in 0..SIDES.len() {
                let Some(to) = self.step(at, side) else {
                    continue;
                };
                let depth = self.depths[to as usize];
                if !(0.0..DEEP).contains(&depth) {
                    continue;
                }
                let across = self.cell * 0.5 * (self.slow[at as usize] + self.slow[to as usize]);
                let beside = |side: usize| self.time(self.step(to, side));
                let (x, y) = (beside(0).min(beside(1)), beside(2).min(beside(3)));
                let time = if (x - y).abs() >= across {
                    x.min(y) + across
                } else {
                    0.5 * (x + y + (2.0 * across * across - (x - y).powi(2)).sqrt())
                };
                self.arrive(to, time.min(FAR_FROM_SHORE));
            }
        }
    }
}

fn slowness(depth: f32) -> f32 {
    (GRAVITY * depth.max(0.0)).sqrt().max(SHORE_SPEED).recip()
}
