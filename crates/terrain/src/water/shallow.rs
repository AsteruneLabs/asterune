use asterune_core_types::terrain::water::{WATER_BLOCK, WATER_BLOCK_SAMPLES};
use glam::{IVec2, Vec2};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::wide::wide;

pub(super) const GRAVITY: f32 = 9.81;
pub(super) const DRY: f32 = 1e-3;
const COURANT: f32 = 0.35;
const SIDE: usize = WATER_BLOCK as usize;
const WIDE: usize = SIDE + 2;
type Around = [[f32; WIDE]; WIDE];
const OUTSIDE: u32 = u32::MAX;
const AT_ONCE: usize = 48;

pub(super) type Cells = [f32; WATER_BLOCK_SAMPLES];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Held {
    Free,
    Source { surface: f32, velocity: Vec2 },
    Level(f32),
    Still(f32),
    Over(f32),
    Drain,
    Edge,
}

const SLOW: f32 = 0.25;
const THIN: f32 = 0.08;

#[derive(Clone)]
pub(super) struct Block {
    pub(super) at: IVec2,
    pub(super) bed: Cells,
    pub(super) drag: Cells,
    pub(super) held: Vec<Held>,
    pub(super) soak: Cells,
    pub(super) roof: Option<Box<Cells>>,
    pub(super) awake: bool,
    pub(super) depth: Cells,
    pub(super) across: Cells,
    pub(super) down: Cells,
}

pub(super) struct Shallow {
    pub(super) cell: f32,
    pub(super) blocks: Vec<Block>,
    index: FxHashMap<IVec2, u32>,
    round: Vec<[u32; 9]>,
    open: bool,
    pub(super) calming: f32,
    next: Vec<[Cells; 2]>,
}

type Rows = [[f32; SIDE]; SIDE];

#[inline(always)]
fn rows(cells: &Cells) -> &Rows {
    bytemuck::cast_ref(cells)
}

#[inline(always)]
fn rows_mut(cells: &mut Cells) -> &mut Rows {
    bytemuck::cast_mut(cells)
}

static OPEN: Cells = [f32::INFINITY; WATER_BLOCK_SAMPLES];
static NOTHING: Cells = [0.0; WATER_BLOCK_SAMPLES];

fn step_of(slot: usize) -> IVec2 {
    IVec2::new(slot as i32 % 3 - 1, slot as i32 / 3 - 1)
}

#[derive(Clone, Copy)]
enum Outside {
    Nothing,
    Under(f32),
}

impl Shallow {
    pub(super) fn new(cell: f32, blocks: Vec<Block>, open: bool) -> Self {
        let index: FxHashMap<IVec2, u32> = blocks
            .iter()
            .enumerate()
            .map(|(index, block)| (block.at, index as u32))
            .collect();
        let round = blocks
            .iter()
            .map(|block| {
                std::array::from_fn(|slot| {
                    index
                        .get(&(block.at + step_of(slot)))
                        .copied()
                        .unwrap_or(OUTSIDE)
                })
            })
            .collect();
        Self {
            cell,
            blocks,
            index,
            round,
            open,
            calming: 0.0,
            next: Vec::new(),
        }
    }

    pub(super) fn find(&self, at: IVec2) -> Option<usize> {
        self.index.get(&at).map(|index| *index as usize)
    }

    pub(super) fn add(&mut self, block: Block) -> usize {
        let new = self.blocks.len();
        let mut round = [OUTSIDE; 9];
        for (slot, beside) in round.iter_mut().enumerate() {
            if let Some(&index) = self.index.get(&(block.at + step_of(slot))) {
                *beside = index;
                self.round[index as usize][8 - slot] = new as u32;
            }
        }
        round[4] = new as u32;
        self.index.insert(block.at, new as u32);
        self.round.push(round);
        self.blocks.push(block);
        new
    }

    pub(super) fn round(&self, block: usize) -> impl Iterator<Item = usize> + '_ {
        self.round[block]
            .iter()
            .filter(|index| **index != OUTSIDE)
            .map(|index| *index as usize)
    }

    pub(super) fn missing(&self, block: usize) -> impl Iterator<Item = IVec2> + '_ {
        let round = self.round[block].iter().enumerate();
        round
            .filter(|(_, index)| **index == OUTSIDE)
            .map(|(slot, _)| step_of(slot))
    }

    pub(super) fn longest_step(&self) -> f32 {
        let fastest = self
            .blocks
            .par_iter()
            .with_min_len(AT_ONCE)
            .filter(|block| block.awake)
            .map(fastest)
            .reduce(|| 0.0, f32::max);
        (COURANT * self.cell / fastest.max(0.5)).min(0.1)
    }

    fn bed_past(&self) -> Outside {
        Outside::Under(if self.open { 0.5 } else { -1e3 })
    }

    pub(super) fn step(&mut self, dt: f32) {
        self.hold(dt);
        self.push(dt);
        self.flow(dt);
    }

    pub(super) fn refill(&mut self) -> f32 {
        let blocks = self.blocks.par_iter_mut().with_min_len(AT_ONCE);
        let awake = blocks.filter(|block| block.awake);
        let taken: Vec<f32> = awake
            .map(|block| {
                let mut taken = 0.0;
                for index in 0..WATER_BLOCK_SAMPLES {
                    if let Held::Still(level) = block.held[index] {
                        let full = (level - block.bed[index]).max(0.0);
                        taken += full - block.depth[index];
                        block.depth[index] = full;
                    }
                }
                taken
            })
            .collect();
        taken.iter().sum()
    }

    pub(super) fn hold(&mut self, dt: f32) {
        let blocks = self.blocks.par_iter_mut().with_min_len(AT_ONCE);
        let awake = blocks.filter(|block| block.awake);
        awake.for_each(|block| {
            for index in 0..WATER_BLOCK_SAMPLES {
                match block.held[index] {
                    Held::Free => {
                        let (depth, soak) = (&mut block.depth[index], block.soak[index]);
                        if soak >= 0.0 {
                            *depth /= 1.0 + soak * dt;
                        } else if *depth < THIN {
                            *depth = (*depth + soak * dt).max(0.0);
                        }
                    }
                    Held::Source { surface, velocity } => {
                        block.depth[index] = (surface - block.bed[index]).max(0.0);
                        if block.depth[index] > DRY {
                            block.across[index] = velocity.x;
                            block.down[index] = velocity.y;
                        }
                    }
                    Held::Over(level) => {
                        let least = level - block.bed[index];
                        block.depth[index] = block.depth[index].max(least);
                    }
                    Held::Level(level) | Held::Still(level) => {
                        block.depth[index] = (level - block.bed[index]).max(0.0);
                    }
                    Held::Drain | Held::Edge => block.depth[index] = 0.0,
                }
            }
        });
    }

    fn around(
        &self,
        block: usize,
        outside: Outside,
        of: impl for<'a> Fn(&'a Block) -> &'a Cells,
    ) -> Around {
        const LAST: usize = SIDE - 1;
        let own = rows(of(&self.blocks[block]));
        let (beside, by) = match outside {
            Outside::Nothing => (rows(&NOTHING), 0.0),
            Outside::Under(by) => (own, by),
        };
        let round = &self.round[block];
        let side = |slot: usize, there: usize, here: usize| match round[slot] {
            OUTSIDE => (beside, here, by),
            from => (rows(of(&self.blocks[from as usize])), there, 0.0),
        };
        let mut out = [[0.0; WIDE]; WIDE];
        for y in 0..SIDE {
            out[y + 1][1..=SIDE].copy_from_slice(&own[y]);
        }
        for (slot, to, there, here) in [(1, 0, LAST, 0), (7, WIDE - 1, 0, LAST)] {
            let (from, row, less) = side(slot, there, here);
            out[to][1..=SIDE].copy_from_slice(&from[row].map(|value| value - less));
        }
        for (slot, to, there, here) in [(3, 0, LAST, 0), (5, WIDE - 1, 0, LAST)] {
            let (from, column, less) = side(slot, there, here);
            for y in 0..SIDE {
                out[y + 1][to] = from[y][column] - less;
            }
        }
        for (slot, y, x) in [(0, 0, 0), (2, 0, 1), (6, 1, 0), (8, 1, 1)] {
            let (from, row, less) = side(slot, (1 - y) * LAST, y * LAST);
            let (_, column, _) = side(slot, (1 - x) * LAST, x * LAST);
            out[y * (WIDE - 1)][x * (WIDE - 1)] = from[row][column] - less;
        }
        out
    }

    fn work_out(
        &mut self,
        of: impl Fn(&Self, usize, &mut [Cells; 2]) + Sync,
        put: impl Fn(&mut Block, &[Cells; 2]) + Sync,
    ) {
        let mut next = std::mem::take(&mut self.next);
        next.resize(self.blocks.len(), [[0.0; WATER_BLOCK_SAMPLES]; 2]);
        let shared = &*self;
        next.par_iter_mut()
            .with_min_len(AT_ONCE)
            .enumerate()
            .filter(|(index, _)| shared.blocks[*index].awake)
            .for_each(|(index, next)| of(shared, index, next));
        for (block, next) in self.blocks.iter_mut().zip(&next) {
            if block.awake {
                put(block, next);
            }
        }
        self.next = next;
    }

    fn push(&mut self, dt: f32) {
        let past = self.bed_past();
        let forces = Forces {
            per_cell: dt / self.cell,
            most: 0.5 * self.cell / dt,
            dt,
            calming: self.calming,
        };
        self.work_out(
            |shared, index, [across, down]| {
                let water = Water {
                    bed: shared.around(index, past, |block| &block.bed),
                    depth: shared.around(index, Outside::Nothing, |block| &block.depth),
                    across: shared.around(index, Outside::Nothing, |block| &block.across),
                    down: shared.around(index, Outside::Nothing, |block| &block.down),
                };
                let drag = &shared.blocks[index].drag;
                wide(
                    #[inline(always)]
                    || {
                        push_sides::<1, 0>(&water, drag, &forces, across);
                        push_sides::<0, 1>(&water, drag, &forces, down);
                    },
                );
                let mut round = shared.round(index);
                if round.any(|beside| shared.blocks[beside].roof.is_some()) {
                    let roof = shared.around(index, Outside::Under(0.0), |block| {
                        block.roof.as_deref().unwrap_or(&OPEN)
                    });
                    shut_sides::<1, 0>(&water, &roof, across);
                    shut_sides::<0, 1>(&water, &roof, down);
                }
            },
            |block, [across, down]| {
                block.across = *across;
                block.down = *down;
            },
        );
    }

    fn flow(&mut self, dt: f32) {
        let per_cell = dt / self.cell;
        let deepest = 2.0 * self.cell / (GRAVITY * dt);
        self.work_out(
            |shared, index, [next, _]| {
                let depth = shared.around(index, Outside::Nothing, |block| &block.depth);
                let across = shared.around(index, Outside::Nothing, |block| &block.across);
                let down = shared.around(index, Outside::Nothing, |block| &block.down);
                wide(
                    #[inline(always)]
                    || flow_cells(&depth, &across, &down, per_cell, deepest, next),
                );
            },
            |block, [depth, _]| block.depth = *depth,
        );
    }

    pub(super) fn velocities(&self, block: usize) -> [Vec2; WATER_BLOCK_SAMPLES] {
        let across = self.around(block, Outside::Nothing, |block| &block.across);
        let down = self.around(block, Outside::Nothing, |block| &block.down);
        std::array::from_fn(|cell| {
            let (x, y) = (cell % SIDE + 1, cell / SIDE + 1);
            Vec2::new(
                (across[y][x] + across[y][x - 1]) * 0.5,
                (down[y][x] + down[y - 1][x]) * 0.5,
            )
        })
    }
}

fn fastest(block: &Block) -> f32 {
    let mut most = [0.0f32; SIDE];
    wide(
        #[inline(always)]
        || fastest_by_column(block, &mut most),
    );
    most.into_iter().fold(0.0, f32::max)
}

#[inline(always)]
fn fastest_by_column(block: &Block, out: &mut [f32; SIDE]) {
    let mut most = *out;
    for y in 0..SIDE {
        let (depth, across) = (&rows(&block.depth)[y], &rows(&block.across)[y]);
        let down = &rows(&block.down)[y];
        for x in 0..SIDE {
            let wave = (GRAVITY * depth[x]).sqrt();
            let speed = wave + across[x].abs().max(down[x].abs());
            most[x] = if speed > most[x] { speed } else { most[x] };
        }
    }
    *out = most;
}

struct Water {
    bed: Around,
    depth: Around,
    across: Around,
    down: Around,
}

struct Forces {
    per_cell: f32,
    most: f32,
    dt: f32,
    calming: f32,
}

#[inline(always)]
fn deeper(depth: &Around, than: f32) -> [bool; WIDE] {
    let mut out = [false; WIDE];
    for (row, out) in depth.iter().zip(&mut out) {
        let mut cells = 0u32;
        for x in 0..WIDE {
            cells += u32::from(row[x] > than);
        }
        *out = cells > 0;
    }
    out
}

#[inline(always)]
fn push_sides<const DX: usize, const DY: usize>(
    water: &Water,
    drag: &Cells,
    forces: &Forces,
    out: &mut Cells,
) {
    let (carried, beside) = if DX == 1 {
        (&water.across, &water.down)
    } else {
        (&water.down, &water.across)
    };
    let wet = deeper(&water.depth, DRY);
    for y in 0..SIDE {
        let (near, far) = (&water.depth[y + 1], &water.depth[y + 1 + DY]);
        if !wet[y + 1] && !wet[y + 1 + DY] {
            rows_mut(out)[y] = [0.0; SIDE];
            continue;
        }
        let (low, high) = (&water.bed[y + 1], &water.bed[y + 1 + DY]);
        let from = [&carried[y], &carried[y + 1], &carried[y + 2]];
        let (behind, ahead) = (&beside[y + DY], &beside[y + 1 + DY]);
        let drag = &rows(drag)[y];
        let mut row_out = [0.0; SIDE];
        for x in 0..SIDE {
            let at = x + 1;
            let (near, far) = (near[at], far[at + DX]);
            let (low, high) = (low[at], high[at + DX]);
            let (over, under) = (low + near, high + far);
            let (dry, dry_far) = (near <= DRY, far <= DRY);
            let stopped = (dry & dry_far) | (dry & (low > under)) | (dry_far & (high > over));
            let round = if DX == 1 {
                ahead[at] + ahead[at + 1] + behind[at] + behind[at + 1]
            } else {
                behind[at] + ahead[at] + behind[at - 1] + ahead[at - 1]
            };
            let own = from[1][at];
            let (vx, vy) = if DX == 1 {
                (own, round * 0.25)
            } else {
                (round * 0.25, own)
            };
            let (here_x, here_y) = (x as f32, y as f32);
            let from_x = here_x - (vx * forces.per_cell).clamp(-1.0, 1.0);
            let from_y = here_y - (vy * forces.per_cell).clamp(-1.0, 1.0);
            let (left, up) = (from_x < here_x, from_y < here_y);
            let tx = from_x - if left { here_x - 1.0 } else { here_x };
            let ty = from_y - if up { here_y - 1.0 } else { here_y };
            let along = |row: &[f32; WIDE]| {
                let (a, b, c) = (row[at - 1], row[at], row[at + 1]);
                let (first, second) = (if left { a } else { b }, if left { b } else { c });
                first + (second - first) * tx
            };
            let (a, b, c) = (along(from[0]), along(from[1]), along(from[2]));
            let (first, second) = (if up { a } else { b }, if up { b } else { c });
            let carried = first + (second - first) * ty;
            let pushed = carried - GRAVITY * forces.per_cell * (under - over);
            let between = ((near + far) * 0.5).max(0.04);
            let speed = (vx * vx + vy * vy).sqrt();
            let calming = forces.calming * (1.0 - speed / SLOW).max(0.0);
            let held = 1.0 + forces.dt * (drag[x] * speed / between + calming);
            let pushed = (pushed / held).max(-forces.most).min(forces.most);
            row_out[x] = if stopped { 0.0 } else { pushed };
        }
        rows_mut(out)[y] = row_out;
    }
}

fn shut_sides<const DX: usize, const DY: usize>(water: &Water, roof: &Around, out: &mut Cells) {
    for (index, out) in out.iter_mut().enumerate() {
        let (x, y) = (index % SIDE + 1, index / SIDE + 1);
        let (fx, fy) = (x + DX, y + DY);
        if roof[y][x] <= water.bed[fy][fx] || roof[fy][fx] <= water.bed[y][x] {
            *out = 0.0;
        }
    }
}

#[inline(always)]
fn flow_cells(
    depth: &Around,
    across: &Around,
    down: &Around,
    per_cell: f32,
    deepest: f32,
    out: &mut Cells,
) {
    let through = |velocity: f32, near: f32, far: f32| {
        velocity * if velocity > 0.0 { near } else { far }.min(deepest)
    };
    let wet = deeper(depth, 0.0);
    for y in 0..SIDE {
        let (above, row, below) = (&depth[y], &depth[y + 1], &depth[y + 2]);
        if wet[y..y + 3] == [false; 3] {
            rows_mut(out)[y] = [0.0; SIDE];
            continue;
        }
        let (across, up, down) = (&across[y + 1], &down[y], &down[y + 1]);
        let mut row_out = [0.0; SIDE];
        for x in 0..SIDE {
            let at = x + 1;
            let here = row[at];
            let gone = through(across[at], here, row[at + 1])
                - through(across[at - 1], row[at - 1], here)
                + through(down[at], here, below[at])
                - through(up[at], above[at], here);
            let left = here - gone * per_cell;
            row_out[x] = if left > 0.0 { left } else { 0.0 };
        }
        rows_mut(out)[y] = row_out;
    }
}
