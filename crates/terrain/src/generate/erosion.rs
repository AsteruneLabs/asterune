use glam::{IVec2, Vec2};
use rayon::prelude::*;

use super::drainage::{Drainage, filled};
use super::grid::Grid;
use crate::noise::Noise;

pub(super) struct Ages<'a> {
    pub(super) aim: &'a [f32],
    pub(super) soft: &'a [f32],
    pub(super) steepest: &'a [f32],
    pub(super) sea: f32,
}

const AGES: u32 = 42;
const FILL_EVERY: u32 = 7;
const RISE: f32 = 0.06;
const CUT: f32 = 0.075;
const CUT_BY_AREA: f32 = 0.44;

pub(super) fn cut(
    heights: &mut Grid,
    ages: &Ages<'_>,
    progress: &mut dyn FnMut(f32) -> bool,
) -> bool {
    for age in 0..AGES {
        if !progress(age as f32 / AGES as f32) {
            return false;
        }
        if age % FILL_EVERY == 0 {
            heights.values = filled(heights, ages.sea, 2e-3 * heights.cell);
        }
        let drainage = Drainage::of(heights, ages.sea, Some(age));
        let sharpness: Vec<f32> = drainage
            .area
            .par_iter()
            .zip(ages.soft)
            .map(|(area, soft)| CUT * soft * area.powf(CUT_BY_AREA))
            .collect();
        let values = &mut heights.values;
        for index in &drainage.order {
            let index = *index as usize;
            let to = drainage.into[index] as usize;
            if to == index {
                continue;
            }
            let away = drainage.away[index];
            let height = values[index] + (ages.aim[index] - values[index]) * RISE;
            let cut = sharpness[index] / away * heights.cell;
            let below = values[to];
            values[index] =
                ((height + cut * below) / (1.0 + cut)).min(below + ages.steepest[index] * away);
        }
    }
    true
}

pub(super) struct Rain<'a> {
    pub(super) noise: Noise,
    pub(super) soft: &'a Grid,
    pub(super) sea: f32,
    pub(super) drops: f32,
}

const BLOCK: i32 = 64;
const MARGIN: i32 = 31;
const ROUNDS: u32 = 5;
const LIFE: u32 = 28;
const REACH: i32 = 2;

pub(super) fn wash(
    heights: &mut Grid,
    rain: &Rain<'_>,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Option<Vec<f32>> {
    let mut laid = vec![0.0; heights.values.len()];
    let blocks = (heights.size + BLOCK - 1) / BLOCK;
    let steps = ROUNDS * 4;
    let brush = brush();
    for step in 0..steps {
        if !progress(step as f32 / steps as f32) {
            return None;
        }
        let first = IVec2::new((step % 2) as i32, (step / 2 % 2) as i32);
        let chosen: Vec<IVec2> = (first.y..blocks.y)
            .step_by(2)
            .flat_map(|y| {
                (first.x..blocks.x)
                    .step_by(2)
                    .map(move |x| IVec2::new(x, y))
            })
            .collect();
        let shared = &*heights;
        let washed: Vec<_> = chosen
            .into_par_iter()
            .map(|block| wash_block(shared, rain, block, step, &brush))
            .collect();
        for (low, high, window) in washed {
            for y in low.y..high.y {
                for x in low.x..high.x {
                    let at = IVec2::new(x, y);
                    let index = heights.index(at);
                    let local = at - low;
                    let slot = (local.y * (high.x - low.x) + local.x) as usize;
                    let change = window[slot] - heights.values[index];
                    laid[index] += change.max(0.0);
                    heights.values[index] = window[slot];
                }
            }
        }
    }
    Some(laid)
}

fn brush() -> Vec<(IVec2, f32)> {
    let mut brush = Vec::new();
    for y in -REACH..=REACH {
        for x in -REACH..=REACH {
            let step = IVec2::new(x, y);
            let weight = REACH as f32 + 0.5 - step.as_vec2().length();
            if weight > 0.0 {
                brush.push((step, weight));
            }
        }
    }
    let total: f32 = brush.iter().map(|(_, weight)| weight).sum();
    for (_, weight) in &mut brush {
        *weight /= total;
    }
    brush
}

fn wash_block(
    heights: &Grid,
    rain: &Rain<'_>,
    block: IVec2,
    step: u32,
    brush: &[(IVec2, f32)],
) -> (IVec2, IVec2, Vec<f32>) {
    const INERTIA: f32 = 0.12;
    const CARRIED: f32 = 1.6;
    const TAKEN: f32 = 0.28;
    const DROPPED: f32 = 0.22;
    const DRIES: f32 = 0.985;
    let low = (block * BLOCK - MARGIN).max(IVec2::ZERO);
    let high = ((block + 1) * BLOCK + MARGIN).min(heights.size);
    let wide = high.x - low.x;
    let mut window = Vec::with_capacity((wide * (high.y - low.y)) as usize);
    for y in low.y..high.y {
        let row = heights.index(IVec2::new(low.x, y));
        window.extend_from_slice(&heights.values[row..row + wide as usize]);
    }
    let slot = |at: IVec2| ((at.y - low.y) * wide + at.x - low.x) as usize;
    let drops = (rain.drops / ROUNDS as f32 * (BLOCK * BLOCK) as f32) as i32;
    let chance = rain.noise.layer(step);
    let number = block.y * 7919 + block.x;
    let scale = 1.0 / heights.cell;
    for drop in 0..drops {
        let start = Vec2::new(
            chance.value2(number, drop * 2),
            chance.value2(number, drop * 2 + 1),
        );
        let mut at = (block * BLOCK).as_vec2() + start * BLOCK as f32;
        let mut way = Vec2::ZERO;
        let (mut speed, mut water, mut load) = (1.0f32, 1.0f32, 0.0f32);
        let inside = |cell: IVec2| {
            (cell - low).cmpge(IVec2::splat(REACH)).all()
                && (high - cell).cmpgt(IVec2::splat(REACH + 1)).all()
        };
        for _ in 0..LIFE {
            let cell = at.floor().as_ivec2();
            if !inside(cell) {
                break;
            }
            let t = at - cell.as_vec2();
            let corner = slot(cell);
            let [a, b, c, d] =
                [0, 1, wide as usize, wide as usize + 1].map(|step| window[corner + step] * scale);
            let height = a * (1.0 - t.x) * (1.0 - t.y)
                + b * t.x * (1.0 - t.y)
                + c * (1.0 - t.x) * t.y
                + d * t.x * t.y;
            if height < rain.sea * scale {
                break;
            }
            let slope = Vec2::new(
                (b - a) * (1.0 - t.y) + (d - c) * t.y,
                (c - a) * (1.0 - t.x) + (d - b) * t.x,
            );
            way = (way * INERTIA - slope * (1.0 - INERTIA)).normalize_or_zero();
            if way == Vec2::ZERO {
                break;
            }
            let next = at + way;
            let there = next.floor().as_ivec2();
            if (there - low).cmplt(IVec2::ZERO).any() || (high - there).cmple(IVec2::ONE).any() {
                break;
            }
            let u = next - there.as_vec2();
            let corner_ = slot(there);
            let [e, f, g, h] =
                [0, 1, wide as usize, wide as usize + 1].map(|step| window[corner_ + step] * scale);
            let after = e * (1.0 - u.x) * (1.0 - u.y)
                + f * u.x * (1.0 - u.y)
                + g * (1.0 - u.x) * u.y
                + h * u.x * u.y;
            let fall = height - after;
            let soft = rain.soft.values[heights.index(cell)];
            let room = fall.max(0.01) * speed * water * CARRIED * soft;
            if load > room || fall < 0.0 {
                let put = if fall < 0.0 {
                    load.min(-fall)
                } else {
                    (load - room) * DROPPED
                };
                load -= put;
                let put = put / scale;
                window[corner] += put * (1.0 - t.x) * (1.0 - t.y);
                window[corner + 1] += put * t.x * (1.0 - t.y);
                window[corner + wide as usize] += put * (1.0 - t.x) * t.y;
                window[corner + wide as usize + 1] += put * t.x * t.y;
            } else {
                let take = ((room - load) * TAKEN).min(fall);
                load += take;
                for (step, weight) in brush {
                    window[slot(cell + *step)] -= take * weight / scale;
                }
            }
            speed = (speed * speed + fall * 3.0).max(0.01).sqrt().min(4.0);
            water *= DRIES;
            at = next;
        }
        let end = at.floor().as_ivec2();
        if inside(end) {
            for (step, weight) in brush {
                window[slot(end + *step)] += load * weight / scale;
            }
        }
    }
    (low, high, window)
}

pub(super) fn settle(heights: &mut Grid, steepest: &Grid, rounds: u32) {
    for _ in 0..rounds {
        let shared = &*heights;
        let moved = shared.each(|at, index| {
            let height = shared.values[index];
            let limit = steepest.values[index];
            let mut change = 0.0;
            for (step, way) in super::drainage::ROUND.into_iter().enumerate() {
                let beside = at + way;
                if !shared.holds(beside) {
                    continue;
                }
                let beside = shared.index(beside);
                let away = super::drainage::far(step) * shared.cell;
                let fall = height - shared.values[beside];
                let most = limit.max(steepest.values[beside]) * away;
                change -= (fall.abs() - most).max(0.0).copysign(fall);
            }
            height + change * 0.1
        });
        heights.values = moved;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slope_of(grid: &Grid) -> f32 {
        let mut most = 0.0f32;
        for y in 0..grid.size.y - 1 {
            for x in 0..grid.size.x - 1 {
                let here = grid.get(IVec2::new(x, y));
                let beside = [IVec2::new(x + 1, y), IVec2::new(x, y + 1)];
                for at in beside {
                    most = most.max((grid.get(at) - here).abs() / grid.cell);
                }
            }
        }
        most
    }

    #[test]
    fn scree_settling_preserves_mass() {
        let mut heap = Grid::new(Vec2::ZERO, 1.0, IVec2::splat(41), |at| {
            if at.distance(Vec2::splat(20.0)) < 4.0 {
                15.0
            } else {
                0.0
            }
        });
        let before: f32 = heap.values.iter().sum();
        let steepest = heap.alike(vec![0.8; heap.values.len()]);
        settle(&mut heap, &steepest, 600);
        let after: f32 = heap.values.iter().sum();
        assert!((after - before).abs() < before * 1e-3, "{before} {after}");
        assert!(slope_of(&heap) < 0.85, "{}", slope_of(&heap));
    }

    #[test]
    fn rain_carries_ground_downhill() {
        let middle = Vec2::splat(64.0);
        let bowl = |at: Vec2| {
            let bumps = Noise::new(5).fbm2(at / 9.0, 2);
            at.distance(middle) * 0.5 + bumps * 2.0
        };
        let mut land = Grid::new(Vec2::ZERO, 1.0, IVec2::splat(129), bowl);
        let bare = land.clone();
        let soft = land.alike(vec![1.0; land.values.len()]);
        let rain = Rain {
            noise: Noise::new(9),
            soft: &soft,
            sea: f32::MIN,
            drops: 2.0,
        };
        let laid = wash(&mut land, &rain, &mut |_| true).unwrap();
        assert!(laid.iter().any(|laid| *laid > 0.05));
        let sum = |grid: &Grid| grid.values.iter().sum::<f32>();
        let kept = sum(&land) / sum(&bare);
        assert!((kept - 1.0).abs() < 1e-3, "{kept}");
        let lie = |grid: &Grid| {
            let away = |index: usize| grid.at(index).as_vec2().distance(middle);
            let heights = grid.values.iter().enumerate();
            heights.map(|(at, height)| away(at) * height).sum::<f32>() / sum(grid)
        };
        assert!(lie(&land) < lie(&bare) - 0.1);
    }
}
