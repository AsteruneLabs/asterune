use std::sync::Arc;

use asterune_core_types::terrain::TerrainDecodeError;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    LiveWater, WATER_BLOCK, WATER_BLOCK_SAMPLES, WaterBlock, WaterOrder, WaterSurface,
};
use glam::{IVec2, IVec3, Vec2, Vec3};
use rayon::prelude::*;

use super::river::{self, Course};
use super::shallow::{Block, Cells, DRY, Held, Shallow};
use super::{QUARTER, beds, falls, lowest_under, still, stride_of};
use crate::compose::compose;

const MOST_BLOCKS: usize = 768;
const MOST_STEPS: f32 = 12.0;
const LOOK: f32 = 1.0;
const CALM: f32 = 0.004;
const SEEP: f32 = 0.004;
const DRAG: f32 = 0.02;
const CALMING: f32 = 0.8;
const HEADROOM: f32 = 4.0;
const TUNNEL: f32 = 12.0;
const FALLEN: f32 = 0.01;

struct Standing {
    surface: Arc<WaterSurface>,
    middle: Vec3,
    reach: f32,
    beds: Vec<f32>,
    taken: f32,
    leak: f32,
    level: f32,
    rested: f32,
    told: f32,
    news: bool,
}

struct Watch {
    depth: Box<Cells>,
    laid: bool,
    changed: u32,
    told: u32,
}

pub(super) struct Live {
    run: Shallow,
    watch: Vec<Watch>,
    standing: Option<Standing>,
    others: Vec<Arc<WaterSurface>>,
    seen: Arc<WaterSurface>,
    clock: u32,
    since_look: f32,
    tells: bool,
}

fn sorted_beds(surface: &WaterSurface) -> Vec<f32> {
    let level = surface.level;
    let mut beds: Vec<f32> = surface
        .blocks
        .values()
        .flat_map(|block| block.bed.iter().copied())
        .filter(|bed| *bed < level)
        .collect();
    beds.par_sort_unstable_by(f32::total_cmp);
    beds
}

impl Standing {
    fn new(surface: Arc<WaterSurface>, middle: Vec3, reach: f32) -> Self {
        let level = surface.level;
        Self {
            beds: sorted_beds(&surface),
            surface,
            middle,
            reach,
            taken: 0.0,
            leak: 0.0,
            level,
            rested: level,
            told: level,
            news: false,
        }
    }

    fn lose(&mut self, volume: f32) {
        let cell = self.surface.cell;
        let wet = self.beds.partition_point(|bed| *bed < self.level);
        if wet > 0 {
            let lowest = self.beds[0];
            let fall = volume / (wet as f32 * cell * cell);
            self.level = (self.level - fall).clamp(lowest, self.middle.y.max(lowest));
        }
    }

    fn holds(&self, at: IVec2) -> bool {
        self.surface.blocks.contains_key(&at)
    }

    fn show(&mut self) -> bool {
        if (self.surface.level - self.level).abs() < 5e-4 {
            return false;
        }
        let surface = Arc::make_mut(&mut self.surface);
        surface.level = self.level;
        surface.max.y = self.level;
        true
    }
}

type Floors = (Box<Cells>, Option<Box<Cells>>);

fn floors(field: &TerrainField, block: IVec2, stride: i32, from: f32) -> Floors {
    const ROWS: i32 = 8;
    #[derive(Clone, Copy, PartialEq)]
    enum Now {
        Open(f32),
        Ground,
        Done,
    }
    let step = stride as f32 * QUARTER;
    let corner = block * WATER_BLOCK * stride;
    let top = ((from + HEADROOM) / step).ceil() as i32 * stride;
    let lowest = lowest_under(field, block, stride, from).min(from) - 1.0;
    let mut now = [Now::Open(f32::INFINITY); WATER_BLOCK_SAMPLES];
    let mut above = [f32::NAN; WATER_BLOCK_SAMPLES];
    let mut bed: Box<Cells> = Box::new([top as f32 * QUARTER; WATER_BLOCK_SAMPLES]);
    let mut roof: Box<Cells> = Box::new([f32::INFINITY; WATER_BLOCK_SAMPLES]);
    let mut left = WATER_BLOCK_SAMPLES;
    let mut row = 0;
    while left > 0 {
        let samples = compose(
            field,
            IVec3::new(corner.x, top - (row + ROWS - 1) * stride, corner.y),
            IVec3::new(WATER_BLOCK, ROWS, WATER_BLOCK),
            stride,
        );
        for down in 0..ROWS {
            let slab = ((ROWS - 1 - down) as usize) * WATER_BLOCK_SAMPLES;
            let y = (top - (row + down) * stride) as f32 * QUARTER;
            for index in 0..WATER_BLOCK_SAMPLES {
                if now[index] == Now::Done {
                    continue;
                }
                let distance = samples.distance[slab + index];
                let over = std::mem::replace(&mut above[index], distance);
                let solid = distance <= 0.0;
                if over.is_nan() {
                    if solid {
                        now[index] = Now::Ground;
                    }
                    continue;
                }
                let cross = y + step * (distance / (distance - over)).clamp(0.0, 1.0);
                match now[index] {
                    Now::Open(under) if solid => {
                        now[index] = Now::Ground;
                        if cross < from {
                            bed[index] = cross;
                            roof[index] = under;
                            now[index] = Now::Done;
                        } else {
                            bed[index] = bed[index].min(cross);
                        }
                    }
                    Now::Open(under) if y < lowest => {
                        bed[index] = lowest;
                        roof[index] = under;
                        now[index] = Now::Done;
                    }
                    Now::Ground if !solid => now[index] = Now::Open(cross),
                    Now::Ground if y < (from - TUNNEL).max(lowest) => now[index] = Now::Done,
                    _ => {}
                }
                if now[index] == Now::Done {
                    left -= 1;
                }
            }
        }
        row += ROWS;
    }
    let roofed = roof.iter().any(|roof| roof.is_finite());
    (bed, roofed.then_some(roof))
}

fn calm(cell: f32, blocks: Vec<Block>) -> Shallow {
    let mut run = Shallow::new(cell, blocks, false);
    run.calming = CALMING;
    run
}

fn cell_of(index: usize) -> IVec2 {
    let index = index as i32;
    IVec2::new(index % WATER_BLOCK, index / WATER_BLOCK)
}

fn water_at(others: &[Arc<WaterSurface>], place: Vec2, bed: f32) -> Option<f32> {
    others
        .iter()
        .filter_map(|other| other.at(place.x, place.y))
        .map(|water| water.surface)
        .filter(|level| *level > bed)
        .reduce(f32::max)
}

impl Live {
    pub(super) fn new(
        field: &TerrainField,
        order: &WaterOrder,
        settled: &Arc<WaterSurface>,
    ) -> Self {
        let mut standing = None;
        let mut others = Vec::new();
        let mut blocks = Vec::new();
        match order {
            WaterOrder::River {
                points,
                speed,
                still,
            } => {
                others.clone_from(still);
                if points.len() > 1 && !settled.is_empty() {
                    let course = Course::new(points);
                    let speed = speed.max(0.05);
                    blocks = river::lay(field, &course, settled.cell, speed, still);
                }
            }
            WaterOrder::Lake { seed, reach } => {
                standing = Some(Standing::new(Arc::clone(settled), *seed, *reach));
            }
            WaterOrder::Sea { .. } => {}
        }
        blocks
            .par_iter_mut()
            .for_each(|block| resume(block, settled));
        let mut run = calm(settled.cell, blocks);
        run.hold(0.0);
        for block in &mut run.blocks {
            block.awake = false;
        }
        let watch = run.blocks.iter().map(|block| Watch {
            depth: Box::new(block.depth),
            laid: true,
            changed: 0,
            told: 0,
        });
        let watch = watch.collect();
        let seen = if standing.is_some() {
            Arc::new(WaterSurface {
                level: settled.level,
                ..WaterSurface::none(settled.cell)
            })
        } else {
            Arc::clone(settled)
        };
        Self {
            run,
            watch,
            standing,
            others,
            seen,
            clock: 0,
            since_look: 0.0,
            tells: false,
        }
    }

    fn stride(&self) -> i32 {
        stride_of(self.run.cell)
    }

    fn blocks_near(&self) -> (IVec2, IVec2) {
        let standing = self.standing.iter();
        let standing = standing.flat_map(|standing| standing.surface.blocks.keys().copied());
        let blocks = self.run.blocks.iter().map(|block| block.at);
        let none = (IVec2::MAX, IVec2::MIN);
        blocks
            .chain(standing)
            .fold(none, |(low, high), at| (low.min(at - 1), high.max(at + 1)))
    }

    fn height_near(&self, at: IVec2) -> Option<f32> {
        let mut highest = None;
        for y in -1..=1 {
            for x in -1..=1 {
                let Some(index) = self.run.find(at + IVec2::new(x, y)) else {
                    continue;
                };
                let block = &self.run.blocks[index];
                for (bed, depth) in block.bed.iter().zip(&block.depth) {
                    if *depth > DRY {
                        highest = Some(highest.unwrap_or(f32::MIN).max(bed + depth));
                    }
                }
            }
        }
        let standing = self.standing.as_ref().map(|standing| standing.level);
        let near = |step: IVec2| {
            self.standing
                .as_ref()
                .is_some_and(|standing| standing.holds(at + step))
        };
        let beside = (-1..=1).any(|y| (-1..=1).any(|x| near(IVec2::new(x, y))));
        match (highest, standing.filter(|_| beside)) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    fn load(&mut self, at: IVec2, (bed, roof): Floors) -> usize {
        let known = self.run.find(at);
        let cell = self.run.cell;
        let place = |index: usize| (at * WATER_BLOCK + cell_of(index)).as_vec2() * cell;
        let open = |index: usize| roof.as_ref().is_none_or(|roof| roof[index].is_infinite());
        let stands = |index: usize| {
            let standing = self.standing.as_ref()?;
            let wet = standing.surface.blocks.get(&at)?.bed[index].is_finite();
            (wet && bed[index] < standing.middle.y && open(index)).then_some(standing.level)
        };
        let mut block = match known {
            Some(index) => {
                let mut block = self.run.blocks[index].clone();
                for index in 0..WATER_BLOCK_SAMPLES {
                    let raised = (bed[index] - block.bed[index]).max(0.0);
                    block.depth[index] = (block.depth[index] - raised).max(0.0);
                    let goes = match block.held[index] {
                        Held::Edge => true,
                        Held::Source { surface: level, .. }
                        | Held::Level(level)
                        | Held::Still(level)
                        | Held::Over(level) => bed[index] >= level || !open(index),
                        Held::Free | Held::Drain => false,
                    };
                    if goes {
                        block.held[index] = Held::Free;
                    }
                    if block.soak[index] > 0.0 || goes {
                        block.soak[index] = -SEEP;
                    }
                }
                block
            }
            None => Block {
                at,
                bed: [0.0; WATER_BLOCK_SAMPLES],
                drag: [DRAG; WATER_BLOCK_SAMPLES],
                held: (0..WATER_BLOCK_SAMPLES)
                    .map(|index| {
                        if let Some(level) = stands(index) {
                            Held::Still(level)
                        } else if !open(index) {
                            Held::Free
                        } else {
                            match water_at(&self.others, place(index), bed[index]) {
                                Some(level) if self.standing.is_some() => Held::Level(level),
                                Some(level) => Held::Still(level),
                                None => Held::Free,
                            }
                        }
                    })
                    .collect(),
                soak: [-SEEP; WATER_BLOCK_SAMPLES],
                roof: None,
                awake: true,
                depth: [0.0; WATER_BLOCK_SAMPLES],
                across: [0.0; WATER_BLOCK_SAMPLES],
                down: [0.0; WATER_BLOCK_SAMPLES],
            },
        };
        for index in 0..WATER_BLOCK_SAMPLES {
            if let Held::Still(level) | Held::Level(level) = block.held[index] {
                block.depth[index] = (level - bed[index]).max(0.0);
            }
        }
        block.bed = *bed;
        block.roof = roof;
        block.awake = true;
        if let Some(standing) = &mut self.standing
            && let Some(old) = standing.surface.blocks.get(&at)
        {
            let bed = std::array::from_fn(|index| match block.held[index] {
                Held::Still(_) => block.bed[index],
                _ => f32::INFINITY,
            });
            if *old.bed != bed {
                let new = Arc::new(WaterBlock {
                    bed: Box::new(bed),
                    ..WaterBlock::clone(old)
                });
                Arc::make_mut(&mut standing.surface).blocks.insert(at, new);
            }
        }
        match known {
            Some(index) => {
                self.run.blocks[index] = block;
                index
            }
            None => {
                self.watch.push(Watch {
                    depth: Box::new(block.depth),
                    laid: false,
                    changed: 0,
                    told: 0,
                });
                self.run.add(block)
            }
        }
    }

    fn spread(&mut self, field: &TerrainField) {
        let along = |step: i32| match step {
            0 => 0..WATER_BLOCK,
            1 => WATER_BLOCK - 2..WATER_BLOCK,
            _ => 0..2,
        };
        let mut wanted: Vec<(IVec2, f32)> = Vec::new();
        for (index, block) in self.run.blocks.iter().enumerate() {
            if !block.awake {
                continue;
            }
            for step in self.run.missing(index) {
                let highest = along(step.y)
                    .flat_map(|y| along(step.x).map(move |x| (y * WATER_BLOCK + x) as usize))
                    .filter(|cell| block.depth[*cell] > DRY && block.held[*cell] == Held::Free)
                    .map(|cell| block.bed[cell] + block.depth[cell])
                    .reduce(f32::max);
                wanted.extend(highest.map(|surface| (block.at + step, surface)));
            }
        }
        wanted.sort_by(|a, b| {
            (a.0.y, a.0.x)
                .cmp(&(b.0.y, b.0.x))
                .then(b.1.total_cmp(&a.1))
        });
        wanted.dedup_by_key(|(at, _)| *at);
        let room = MOST_BLOCKS.saturating_sub(self.run.blocks.len());
        for (at, from) in wanted.drain(room.min(wanted.len())..) {
            let _ = from;
            self.end_at(at);
        }
        let stride = self.stride();
        let grounds: Vec<_> = wanted
            .into_par_iter()
            .map(|(at, from)| (at, floors(field, at, stride, from)))
            .collect();
        for (at, ground) in grounds {
            self.load(at, ground);
        }
    }

    fn end_at(&mut self, at: IVec2) {
        const LAST: i32 = WATER_BLOCK - 1;
        for y in -1..=1 {
            for x in -1..=1 {
                let Some(beside) = self.run.find(at - IVec2::new(x, y)) else {
                    continue;
                };
                let faces = |v: i32, step: i32| step == 0 || v == if step > 0 { LAST } else { 0 };
                let block = &mut self.run.blocks[beside];
                for index in 0..WATER_BLOCK_SAMPLES {
                    let cell = cell_of(index);
                    if faces(cell.x, x) && faces(cell.y, y) && block.held[index] == Held::Free {
                        block.held[index] = Held::Drain;
                    }
                }
            }
        }
    }

    fn rouse(&mut self, dt: f32) -> Vec<bool> {
        let moved: Vec<bool> = self
            .run
            .blocks
            .par_iter()
            .zip(&self.watch)
            .map(|(block, watch)| {
                let changes = block.depth.iter().zip(watch.depth.iter());
                block.awake && changes.into_iter().any(|(a, b)| (a - b).abs() > CALM)
            })
            .collect();
        let near = |run: &Shallow, block: usize| run.round(block).any(|beside| moved[beside]);
        self.since_look += dt;
        let look = self.since_look >= LOOK;
        for block in 0..self.run.blocks.len() {
            let stirred = near(&self.run, block);
            let watch = &mut self.watch[block];
            let awake = &mut self.run.blocks[block].awake;
            if stirred && !*awake {
                *awake = true;
                *watch.depth = self.run.blocks[block].depth;
            } else if look && *awake {
                *awake = stirred;
                *watch.depth = self.run.blocks[block].depth;
            }
        }
        if look {
            if let Some(standing) = &mut self.standing {
                standing.leak = standing.taken / self.since_look;
                standing.taken = 0.0;
                standing.rested = standing.level;
            }
            self.since_look = 0.0;
        }
        moved
    }

    fn is_still(&self) -> bool {
        self.run.blocks.iter().all(|block| !block.awake)
    }

    fn leaks(&self) -> bool {
        const LEAST: f32 = 1e-3;
        let standing = self.standing.as_ref();
        standing.is_some_and(|standing| standing.leak.abs() >= LEAST)
    }

    fn drain_at_rest(&mut self, dt: f32) -> bool {
        if !self.leaks() {
            return false;
        }
        let Some(standing) = &mut self.standing else {
            return false;
        };
        standing.lose(standing.leak * dt);
        if (standing.level - standing.rested).abs() > FALLEN {
            standing.rested = standing.level;
            for block in &mut self.run.blocks {
                let has = |held: fn(&Held) -> bool| block.held.iter().any(held);
                block.awake =
                    has(|held| matches!(held, Held::Still(_))) && has(|held| *held == Held::Free);
            }
        }
        standing.show()
    }

    fn join(&mut self, field: &TerrainField) {
        const SAME: f32 = 0.03;
        let Some(standing) = &self.standing else {
            return;
        };
        let level = standing.level;
        let deep = |block: &Block, index: usize| {
            block.held[index] == Held::Free && block.depth[index] > SAME
        };
        let filled = |block: &Block| {
            (0..WATER_BLOCK_SAMPLES)
                .filter(|index| deep(block, *index))
                .all(|index| (block.bed[index] + block.depth[index] - level).abs() < SAME)
        };
        let any = |block: &Block| (0..WATER_BLOCK_SAMPLES).any(|index| deep(block, index));
        if !self.run.blocks.iter().all(filled) || !self.run.blocks.iter().any(any) {
            return;
        }
        let seed = standing.middle.with_y(level);
        let whole = still::lake(field, seed, standing.reach);
        let side = IVec2::splat(WATER_BLOCK);
        let got = |at: IVec2| {
            let (block, cell) = (at.div_euclid(side), at.rem_euclid(side));
            let index = (cell.y * WATER_BLOCK + cell.x) as usize;
            let old = standing.surface.blocks.get(&block);
            old.is_some_and(|old| old.bed[index].is_finite())
                || self
                    .run
                    .find(block)
                    .is_some_and(|run| self.run.blocks[run].depth[index] > DRY)
        };
        let reached = whole.blocks.par_iter().all(|(at, block)| {
            (0..WATER_BLOCK_SAMPLES).all(|index| {
                let cell = *at * WATER_BLOCK + cell_of(index);
                block.bed[index] >= level - SAME
                    || got(cell)
                    || (0..9).any(|step| got(cell + IVec2::new(step % 3 - 1, step / 3 - 1)))
            })
        });
        if !reached || whole.is_empty() {
            return;
        }
        let middle = standing.middle;
        let mut joined = Standing::new(Arc::new(whole), middle, standing.reach);
        joined.news = true;
        self.standing = Some(joined);
        self.stop_running();
    }

    fn stop_running(&mut self) {
        self.run = calm(self.run.cell, Vec::new());
        self.watch.clear();
        let seen = Arc::make_mut(&mut self.seen);
        seen.blocks.clear();
        seen.falls.clear();
        river::bound(seen);
    }

    fn forget_dry(&mut self) {
        let tells = self.tells;
        let dry = |block: &Block, watch: &Watch| {
            let untold = tells && watch.changed > watch.told;
            !watch.laid && !untold && !block.awake && block.depth.iter().all(|depth| *depth <= DRY)
        };
        let blocks = self.run.blocks.iter().zip(&self.watch);
        if blocks.filter(|(block, watch)| dry(block, watch)).count() < 32 {
            return;
        }
        let cell = self.run.cell;
        let run = std::mem::replace(&mut self.run, calm(cell, Vec::new()));
        let kept: (Vec<Block>, Vec<Watch>) = run
            .blocks
            .into_iter()
            .zip(std::mem::take(&mut self.watch))
            .filter(|(block, watch)| !dry(block, watch))
            .unzip();
        self.run = calm(cell, kept.0);
        self.watch = kept.1;
    }

    fn hold_level(&mut self) {
        let Some(standing) = &self.standing else {
            return;
        };
        let level = standing.level;
        self.run.blocks.par_iter_mut().for_each(|block| {
            for held in &mut block.held {
                if let Held::Still(at) = held {
                    *at = level;
                }
            }
        });
    }

    fn show(&mut self, blocks: impl IntoParallelIterator<Item = usize>) {
        let run = &self.run;
        let made: Vec<_> = blocks
            .into_par_iter()
            .map(|index| (run.blocks[index].at, river::seen(run, index)))
            .collect();
        if made.is_empty() {
            return;
        }
        let seen = Arc::make_mut(&mut self.seen);
        for (at, block) in made {
            match block {
                Some(block) => seen.blocks.insert(at, block),
                None => seen.blocks.remove(&at),
            };
        }
        river::bound(seen);
    }

    fn write(&self, blocks: &[usize], outline: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let standing = self.standing.as_ref();
        let level = standing.map_or(0.0, |standing| standing.level);
        out.extend(level.to_le_bytes());
        let outline = standing.filter(|_| outline);
        push(
            &mut out,
            outline.map_or(0, |held| held.surface.blocks.len()),
        );
        for (at, block) in outline.iter().flat_map(|held| held.surface.blocks.iter()) {
            out.extend(at.x.to_le_bytes());
            out.extend(at.y.to_le_bytes());
            write_mask(&mut out, |index| block.bed[index].is_finite());
        }
        push(&mut out, blocks.len());
        for &index in blocks {
            let block = &self.run.blocks[index];
            let wet = |index: usize| block.depth[index] > DRY && block.held[index] == Held::Free;
            out.extend(block.at.x.to_le_bytes());
            out.extend(block.at.y.to_le_bytes());
            let highest = (0..WATER_BLOCK_SAMPLES)
                .filter(|index| wet(*index))
                .map(|index| block.bed[index] + block.depth[index])
                .fold(f32::MIN, f32::max);
            out.extend(highest.to_le_bytes());
            write_mask(&mut out, wet);
            for index in (0..WATER_BLOCK_SAMPLES).filter(|index| wet(*index)) {
                let depth = (block.depth[index] * DEPTHS).round().min(65_535.0) as u16;
                out.extend(depth.to_le_bytes());
                out.push(pack_speed(block.across[index]) as u8);
                out.push(pack_speed(block.down[index]) as u8);
            }
        }
        out
    }

    fn weight(&self, block: usize) -> usize {
        let block = &self.run.blocks[block];
        let wet = block.depth.iter().filter(|depth| **depth > DRY).count();
        45 + wet * 4
    }
}

const DEPTHS: f32 = 512.0;
const FASTEST: f32 = 20.0;

fn pack_speed(speed: f32) -> i8 {
    let share = (speed.abs() / FASTEST).min(1.0).sqrt();
    (share.copysign(speed) * 127.0).round() as i8
}

fn unpack_speed(packed: u8) -> f32 {
    let share = f32::from(packed as i8) / 127.0;
    share * share.abs() * FASTEST
}

fn push(out: &mut Vec<u8>, count: usize) {
    out.extend((count as u32).to_le_bytes());
}

fn write_mask(out: &mut Vec<u8>, set: impl Fn(usize) -> bool) {
    if (0..WATER_BLOCK_SAMPLES).all(&set) {
        out.push(1);
        return;
    }
    out.push(0);
    for byte in 0..WATER_BLOCK_SAMPLES / 8 {
        out.push((0..8).fold(0, |bits, bit| bits | u8::from(set(byte * 8 + bit)) << bit));
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], TerrainDecodeError> {
        let (head, rest) = self
            .0
            .split_first_chunk()
            .ok_or(TerrainDecodeError::Truncated)?;
        self.0 = rest;
        Ok(*head)
    }

    fn number(&mut self) -> Result<f32, TerrainDecodeError> {
        let value = f32::from_le_bytes(self.bytes()?);
        if value.is_finite() && value.abs() <= 1.0e6 {
            Ok(value)
        } else {
            Err(TerrainDecodeError::BadTile)
        }
    }

    fn count(&mut self) -> Result<usize, TerrainDecodeError> {
        Ok(u32::from_le_bytes(self.bytes()?) as usize)
    }

    fn place(&mut self) -> Result<IVec2, TerrainDecodeError> {
        const FARTHEST: i32 = 1 << 20;
        let mut axis = || {
            let at = i32::from_le_bytes(self.bytes()?);
            (-FARTHEST..=FARTHEST)
                .contains(&at)
                .then_some(at)
                .ok_or(TerrainDecodeError::BadTile)
        };
        Ok(IVec2::new(axis()?, axis()?))
    }

    fn mask(&mut self) -> Result<[bool; WATER_BLOCK_SAMPLES], TerrainDecodeError> {
        let [whole] = self.bytes()?;
        if whole == 1 {
            return Ok([true; WATER_BLOCK_SAMPLES]);
        }
        let bits: [u8; WATER_BLOCK_SAMPLES / 8] = self.bytes()?;
        Ok(std::array::from_fn(|index| {
            bits[index / 8] >> (index % 8) & 1 == 1
        }))
    }
}

fn resume(block: &mut Block, settled: &WaterSurface) {
    let corner = block.at * WATER_BLOCK;
    for index in 0..WATER_BLOCK_SAMPLES {
        let at = corner + cell_of(index);
        let Some(here) = settled.sample(at) else {
            block.depth[index] = 0.0;
            (block.across[index], block.down[index]) = (0.0, 0.0);
            continue;
        };
        let speed = |step: IVec2| settled.sample(at + step).map(|water| water.velocity);
        let between = |a: f32, b: Option<f32>| b.map_or(0.0, |b| (a + b) * 0.5);
        block.depth[index] = (here.surface - block.bed[index]).max(0.0);
        block.across[index] = between(here.velocity.x, speed(IVec2::X).map(|speed| speed.x));
        block.down[index] = between(here.velocity.z, speed(IVec2::Y).map(|speed| speed.z));
    }
}

impl LiveWater for Live {
    fn disturb(
        &mut self,
        field: &TerrainField,
        boxes: &[(Vec3, Vec3)],
        others: Option<&[Arc<WaterSurface>]>,
    ) {
        if let Some(others) = others {
            self.others = others.to_vec();
            let (cell, lake) = (self.run.cell, self.standing.is_some());
            let others = &self.others;
            self.run.blocks.par_iter_mut().for_each(|block| {
                for index in 0..WATER_BLOCK_SAMPLES {
                    let met = match block.held[index] {
                        Held::Level(level) => lake.then_some(level),
                        Held::Still(level) | Held::Over(level) => (!lake).then_some(level),
                        _ => None,
                    };
                    let Some(was) = met else { continue };
                    let place = (block.at * WATER_BLOCK + cell_of(index)).as_vec2() * cell;
                    let level = water_at(others, place, block.bed[index]);
                    if level == Some(was) {
                        continue;
                    }
                    block.awake = true;
                    block.held[index] = match (level, block.held[index]) {
                        (Some(level), Held::Over(_)) => Held::Over(level),
                        (Some(level), Held::Level(_)) => Held::Level(level),
                        (Some(level), _) => Held::Still(level),
                        (None, _) => Held::Free,
                    };
                }
            });
        }
        let side = WATER_BLOCK as f32 * self.run.cell;
        let mut wanted: Vec<IVec2> = Vec::new();
        let (first, last) = self.blocks_near();
        for (min, max) in boxes {
            let cell = self.run.cell;
            let edge = |at: Vec3| (Vec2::new(at.x, at.z) / side).floor().as_ivec2();
            let (low, high) = (edge(*min - cell).max(first), edge(*max + cell).min(last));
            for y in low.y..=high.y {
                for x in low.x..=high.x {
                    wanted.push(IVec2::new(x, y));
                }
            }
        }
        wanted.sort_unstable_by_key(|at| (at.y, at.x));
        wanted.dedup();
        let (live, stride) = (&*self, self.stride());
        let grounds: Vec<_> = wanted
            .into_par_iter()
            .filter(|at| live.run.find(*at).is_some() || live.standing.is_some())
            .filter_map(|at| Some((at, floors(field, at, stride, live.height_near(at)?))))
            .collect();
        for (at, ground) in grounds {
            if self.run.find(at).is_some() || self.run.blocks.len() < MOST_BLOCKS {
                let index = self.load(at, ground);
                self.watch[index].changed = self.clock.max(1);
            }
        }
    }

    fn step(&mut self, field: &TerrainField, dt: f32) -> bool {
        self.clock += 1;
        if self.is_still() {
            return self.drain_at_rest(dt);
        }
        let steps = (dt / self.run.longest_step()).ceil().clamp(1.0, MOST_STEPS);
        for _ in 0..steps as usize {
            self.run.step(dt / steps);
            if let Some(standing) = &mut self.standing {
                let volume = self.run.refill() * self.run.cell * self.run.cell;
                standing.taken += volume;
                standing.lose(volume);
            }
        }
        self.hold_level();
        self.spread(field);
        let looked = self.since_look + dt >= LOOK;
        let moved = self.rouse(dt);
        for (watch, moved) in self.watch.iter_mut().zip(&moved) {
            if *moved {
                watch.changed = self.clock;
            }
        }
        let shown: Vec<usize> = (0..self.run.blocks.len())
            .filter(|block| self.run.blocks[*block].awake || moved[*block])
            .collect();
        self.show(shown);
        if looked {
            self.forget_dry();
            if self.is_still() {
                self.join(field);
            }
            let found = falls::find(&self.seen);
            if found != self.seen.falls {
                Arc::make_mut(&mut self.seen).falls = found;
            }
        }
        if let Some(standing) = &mut self.standing {
            standing.show();
        }
        true
    }

    fn is_resting(&self) -> bool {
        self.is_still() && !self.leaks()
    }

    fn still(&self) -> Option<Arc<WaterSurface>> {
        let standing = self.standing.as_ref()?;
        Some(Arc::clone(&standing.surface))
    }

    fn running(&self) -> Arc<WaterSurface> {
        Arc::clone(&self.seen)
    }

    fn news(&mut self, most: usize) -> Option<Vec<u8>> {
        const LEVEL: f32 = 0.005;
        self.tells = true;
        let mut waiting: Vec<usize> = (0..self.watch.len())
            .filter(|block| self.watch[*block].changed > self.watch[*block].told)
            .collect();
        let standing = self.standing.as_ref();
        let outline = standing.is_some_and(|standing| standing.news);
        let fallen = standing.is_some_and(|at| (at.level - at.told).abs() > LEVEL);
        if waiting.is_empty() && !outline && !fallen {
            return None;
        }
        waiting.sort_by_key(|block| self.watch[*block].told);
        let mut bytes = 0;
        let count = waiting.iter().take_while(|block| {
            let fits = bytes < most;
            bytes += self.weight(**block);
            fits
        });
        let count = count.count();
        waiting.truncate(count);
        let told = self.write(&waiting, outline);
        for block in waiting {
            self.watch[block].told = self.clock.max(1);
        }
        if let Some(standing) = &mut self.standing {
            standing.told = standing.level;
            standing.news = false;
        }
        Some(told)
    }

    fn all(&self, most: usize) -> Vec<Vec<u8>> {
        let changed: Vec<usize> = (0..self.watch.len())
            .filter(|block| self.watch[*block].changed > 0)
            .collect();
        let mut parts = Vec::new();
        let mut rest = &changed[..];
        loop {
            let mut bytes = 0;
            let count = rest.iter().take_while(|block| {
                let fits = bytes < most;
                bytes += self.weight(**block);
                fits
            });
            let count = count.count();
            parts.push(self.write(&rest[..count], parts.is_empty()));
            rest = &rest[count..];
            if rest.is_empty() {
                return parts;
            }
        }
    }

    fn take(&mut self, field: &TerrainField, bytes: &[u8]) -> Result<(), TerrainDecodeError> {
        let mut from = Reader(bytes);
        let level = from.number()?;
        let count = from.count()?;
        let mut outline = Vec::new();
        for _ in 0..count {
            outline.push((from.place()?, from.mask()?));
        }
        let stride = self.stride();
        if self.standing.is_some() && !outline.is_empty() {
            self.stop_running();
        }
        if let Some(standing) = &mut self.standing {
            if !outline.is_empty() {
                let top = standing.middle.y;
                let old = &standing.surface;
                let blocks = outline
                    .into_par_iter()
                    .map(|(at, wet)| {
                        let deepest = (top - lowest_under(field, at, stride, top)).max(1.0);
                        let mut bed = beds(field, at, stride, top, deepest);
                        for (bed, wet) in bed.iter_mut().zip(wet) {
                            if !wet {
                                *bed = f32::INFINITY;
                            }
                        }
                        let shore = old.blocks.get(&at).and_then(|block| block.shore.clone());
                        let made = WaterBlock {
                            bed,
                            flow: None,
                            shore,
                        };
                        (at, Arc::new(made))
                    })
                    .collect();
                let mut surface = WaterSurface::clone(old);
                surface.blocks = blocks;
                surface.level = top;
                standing.beds = sorted_beds(&surface);
                standing.surface = Arc::new(surface);
            }
            standing.level = level.min(standing.middle.y);
            standing.rested = standing.level;
            standing.show();
        }
        self.hold_level();
        self.clock += 1;
        for _ in 0..from.count()? {
            let at = from.place()?;
            let highest = f32::from_le_bytes(from.bytes()?);
            let wet = from.mask()?;
            let index = match self.run.find(at) {
                Some(index) => index,
                None if self.run.blocks.len() >= MOST_BLOCKS => return Ok(()),
                None => {
                    let near = self.height_near(at).unwrap_or(0.0);
                    let from = highest.max(near).clamp(-1.0e6, 1.0e6);
                    self.load(at, floors(field, at, stride, from))
                }
            };
            let block = &mut self.run.blocks[index];
            block.awake = true;
            for (index, wet) in wet.into_iter().enumerate() {
                let (mut depth, mut across, mut down) = (0.0, 0.0, 0.0);
                if wet {
                    depth = f32::from(u16::from_le_bytes(from.bytes()?)) / DEPTHS;
                    let [x, y] = from.bytes()?;
                    (across, down) = (unpack_speed(x), unpack_speed(y));
                }
                if block.held[index] == Held::Free {
                    block.depth[index] = depth;
                    block.across[index] = across;
                    block.down[index] = down;
                }
            }
            self.watch[index].changed = self.clock;
        }
        Ok(())
    }
}
