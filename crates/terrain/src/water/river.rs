use std::sync::Arc;

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    RiverPoint, WATER_BLOCK, WATER_BLOCK_SAMPLES, WaterBlock, WaterFlow, WaterSurface, river_margin,
};
use glam::{IVec2, Vec2, Vec3};
use rayon::prelude::*;

use super::shallow::{Block, DRY, GRAVITY, Held, Shallow};
use super::{beds, lowest_under, stride_of};

const CELLS: [(f32, f32); 3] = [(4.0, 240.0), (2.0, 40.0), (1.0, 10.0)];
const NARROW: [(f32, f32); 1] = [(1.0, 60.0)];
const MOST_STEPS: usize = 4000;
const HEADROOM: f32 = 3.0;
const SOAK: f32 = 6.0;
const DRAG: (f32, f32) = (0.008, 0.07);

#[derive(Clone, Copy)]
struct Near {
    point: RiverPoint,
    distance: f32,
    along: Vec2,
    fall: f32,
    from_start: f32,
    to_end: f32,
}

pub(super) struct Course<'a> {
    points: &'a [RiverPoint],
    at: Vec<f32>,
}

impl<'a> Course<'a> {
    pub(super) fn new(points: &'a [RiverPoint]) -> Self {
        let mut far = 0.0;
        let mut at = vec![0.0];
        for pair in points.windows(2) {
            far += flat(pair[1].position - pair[0].position).length();
            at.push(far);
        }
        Self { points, at }
    }

    fn near(&self, segments: &[u32], at: Vec2) -> Option<Near> {
        let last = self.points.len() - 2;
        let mut best: Option<Near> = None;
        for &segment in segments {
            let segment = segment as usize;
            let (a, b) = (&self.points[segment], &self.points[segment + 1]);
            let start = flat(a.position);
            let run = flat(b.position) - start;
            let length = run.length();
            if length < 1e-4 {
                continue;
            }
            let along = run / length;
            let raw = (at - start).dot(along);
            let t = (raw / length).clamp(0.0, 1.0);
            let distance = at.distance(start + run * t);
            if best.is_some_and(|best| best.distance <= distance) {
                continue;
            }
            let mix = |a: f32, b: f32| a + (b - a) * t;
            let from_start = if segment == 0 {
                raw
            } else {
                self.at[segment] + raw
            };
            let to_end = if segment == last {
                length - raw
            } else {
                self.at[last + 1] - self.at[segment] - raw
            };
            best = Some(Near {
                point: RiverPoint {
                    position: a.position.lerp(b.position, t),
                    half_width: mix(a.half_width, b.half_width),
                    depth: mix(a.depth, b.depth),
                },
                distance,
                along,
                fall: ((a.position.y - b.position.y) / length).max(0.0),
                from_start,
                to_end,
            });
        }
        best
    }
}

fn flat(at: Vec3) -> Vec2 {
    Vec2::new(at.x, at.z)
}

pub(super) fn run(
    field: &TerrainField,
    points: &[RiverPoint],
    speed: f32,
    still: &[Arc<WaterSurface>],
) -> WaterSurface {
    if points.len() < 2 {
        return WaterSurface::none(1.0);
    }
    settle(field, points, speed.max(0.05), still)
        .map_or_else(|| WaterSurface::none(cell_for(points)), |run| surface(&run))
}

fn settle(
    field: &TerrainField,
    points: &[RiverPoint],
    speed: f32,
    still: &[Arc<WaterSurface>],
) -> Option<Shallow> {
    let cell = cell_for(points);
    let course = Course::new(points);
    let levels: &[_] = if mean_half_width(points) < 2.0 * cell {
        &NARROW
    } else {
        &CELLS
    };
    let mut settled: Option<Shallow> = None;
    for (times, longest) in levels {
        let blocks = lay(field, &course, cell * times, speed, still);
        let mut run = Shallow::new(cell * times, blocks, true);
        if let Some(wide) = &settled {
            let blocks = run.blocks.par_iter_mut();
            blocks.for_each(|block| pour(wide, block, cell * times));
        }
        until_steady(&mut run, *longest);
        settled = Some(run);
    }
    settled
}

fn until_steady(run: &mut Shallow, longest: f32) {
    const LOOK: f32 = 5.0;
    const STEADY: f32 = 0.002;
    const EVERY: usize = 8;
    let mut last = vec![f32::INFINITY; run.blocks.len()];
    let mut sum = vec![0.0; run.blocks.len()];
    let (mut time, mut looked, mut count) = (0.0, 0.0, 0.0);
    for step in 0..MOST_STEPS {
        let dt = run.longest_step();
        run.step(dt);
        time += dt;
        if time >= longest {
            return;
        }
        if step % EVERY == 0 {
            for (sum, block) in sum.iter_mut().zip(&run.blocks) {
                *sum += block.depth.iter().sum::<f32>() / WATER_BLOCK_SAMPLES as f32;
            }
            count += 1.0;
        }
        if time - looked >= LOOK {
            looked = time;
            let mut steady = true;
            for (sum, last) in sum.iter_mut().zip(&mut last) {
                let mean = std::mem::take(sum) / count;
                steady &= (mean - *last).abs() < STEADY;
                *last = mean;
            }
            count = 0.0;
            if steady {
                return;
            }
        }
    }
}

fn pour(from: &Shallow, block: &mut Block, cell: f32) {
    let side = IVec2::splat(WATER_BLOCK);
    let find = |at: IVec2| {
        let index = from.find(at.div_euclid(side))?;
        let local = at.rem_euclid(side);
        Some((
            &from.blocks[index],
            (local.y * WATER_BLOCK + local.x) as usize,
        ))
    };
    for index in 0..WATER_BLOCK_SAMPLES {
        if matches!(block.held[index], Held::Drain | Held::Edge) {
            continue;
        }
        let local = IVec2::new(index as i32 % WATER_BLOCK, index as i32 / WATER_BLOCK);
        let place = (block.at * WATER_BLOCK + local).as_vec2() * (cell / from.cell);
        let low = place.floor();
        let t = place - low;
        let (mut surface, mut weight, mut across, mut down) = (0.0, 0.0, 0.0, 0.0);
        for (step, share) in [
            (IVec2::ZERO, (1.0 - t.x) * (1.0 - t.y)),
            (IVec2::X, t.x * (1.0 - t.y)),
            (IVec2::Y, (1.0 - t.x) * t.y),
            (IVec2::ONE, t.x * t.y),
        ] {
            let Some((wide, cell)) = find(low.as_ivec2() + step) else {
                continue;
            };
            if wide.depth[cell] > DRY && share > 0.0 {
                surface += (wide.bed[cell] + wide.depth[cell]) * share;
                across += wide.across[cell] * share;
                down += wide.down[cell] * share;
                weight += share;
            }
        }
        let depth = if weight > 0.0 {
            (surface / weight - block.bed[index]).max(0.0)
        } else {
            0.0
        };
        block.depth[index] = depth;
        (block.across[index], block.down[index]) = if depth > DRY {
            (across / weight, down / weight)
        } else {
            (0.0, 0.0)
        };
    }
}

fn mean_half_width(points: &[RiverPoint]) -> f32 {
    points.iter().map(|point| point.half_width).sum::<f32>() / points.len() as f32
}

fn cell_for(points: &[RiverPoint]) -> f32 {
    if mean_half_width(points) < 3.0 {
        0.5
    } else {
        1.0
    }
}

pub(super) fn lay(
    field: &TerrainField,
    course: &Course,
    cell: f32,
    speed: f32,
    still: &[Arc<WaterSurface>],
) -> Vec<Block> {
    let side = WATER_BLOCK as f32 * cell;
    let mut touched: std::collections::BTreeMap<(i32, i32), Vec<u32>> = Default::default();
    for (index, pair) in course.points.windows(2).enumerate() {
        let widest = pair[0].half_width.max(pair[1].half_width);
        let reach = Vec2::splat(widest + river_margin(widest));
        let (a, b) = (flat(pair[0].position), flat(pair[1].position));
        let low = ((a.min(b) - reach) / side).floor().as_ivec2();
        let high = ((a.max(b) + reach) / side).floor().as_ivec2();
        for y in low.y..=high.y {
            for x in low.x..=high.x {
                touched.entry((y, x)).or_default().push(index as u32);
            }
        }
    }
    let stride = stride_of(cell);
    touched
        .into_par_iter()
        .filter_map(|((y, x), segments)| {
            let at = IVec2::new(x, y);
            let heights = segments.iter().flat_map(|segment| {
                let segment = *segment as usize;
                [
                    course.points[segment].position.y,
                    course.points[segment + 1].position.y,
                ]
            });
            let (low, high) = heights.fold((f32::MAX, f32::MIN), |(low, high), y| {
                (low.min(y), high.max(y))
            });
            let deepest = segments
                .iter()
                .map(|segment| course.points[*segment as usize].depth)
                .fold(0.0, f32::max);
            let top = high + HEADROOM;
            let low = low.max(lowest_under(field, at, stride, f32::INFINITY).min(top));
            let bed = beds(field, at, stride, top, top - low + deepest * 2.0 + 8.0);
            let mut block = Block {
                at,
                bed: *bed,
                drag: [DRAG.0; WATER_BLOCK_SAMPLES],
                held: vec![Held::Free; WATER_BLOCK_SAMPLES],
                soak: [0.0; WATER_BLOCK_SAMPLES],
                roof: None,
                awake: true,
                depth: [0.0; WATER_BLOCK_SAMPLES],
                across: [0.0; WATER_BLOCK_SAMPLES],
                down: [0.0; WATER_BLOCK_SAMPLES],
            };
            let mut any = false;
            for index in 0..WATER_BLOCK_SAMPLES {
                let local = IVec2::new(index as i32 % WATER_BLOCK, index as i32 / WATER_BLOCK);
                let place = (at * WATER_BLOCK + local).as_vec2() * cell;
                let Some(near) = course.near(&segments, place) else {
                    continue;
                };
                let width = near.point.half_width;
                let spilt = (near.distance - width) / river_margin(width);
                if spilt > 1.0 {
                    block.held[index] = Held::Edge;
                    continue;
                }
                any = true;
                block.soak[index] = SOAK * ((spilt - 0.4) / 0.6).clamp(0.0, 1.0).powi(2);
                let depth = near.point.depth.max(0.1);
                block.drag[index] =
                    (GRAVITY * near.fall * depth / (speed * speed)).clamp(DRAG.0, DRAG.1);
                let surface = near.point.position.y;
                let velocity = near.along * speed;
                let inside = near.distance <= width;
                let met = still
                    .iter()
                    .filter_map(|still| still.at(place.x, place.y))
                    .map(|water| water.surface)
                    .filter(|level| *level > block.bed[index])
                    .reduce(f32::max);
                if let Some(level) = met {
                    let deep = level - block.bed[index] >= near.point.depth;
                    block.held[index] = if deep {
                        Held::Still(level)
                    } else {
                        Held::Over(level)
                    };
                } else if near.from_start < 0.0 || near.to_end < 2.0 * cell {
                    let past = near.from_start < 0.0 || near.to_end < 0.0;
                    block.held[index] = if past && !inside {
                        Held::Drain
                    } else {
                        Held::Level(surface)
                    };
                } else if inside && near.from_start < 2.0 * cell {
                    block.held[index] = Held::Source { surface, velocity };
                }
                if inside && !matches!(block.held[index], Held::Drain | Held::Edge) {
                    block.depth[index] = (surface - block.bed[index]).max(0.0);
                    if block.depth[index] > DRY {
                        block.across[index] = velocity.x;
                        block.down[index] = velocity.y;
                    }
                }
            }
            any.then_some(block)
        })
        .collect()
}

pub(super) fn seen(run: &Shallow, index: usize) -> Option<Arc<WaterBlock>> {
    const THIN: f32 = 0.03;
    let block = &run.blocks[index];
    let wet: [bool; WATER_BLOCK_SAMPLES] = std::array::from_fn(|cell| {
        let depth = block.depth[cell];
        depth > THIN
            && match block.held[cell] {
                Held::Still(_) => false,
                Held::Over(level) => block.bed[cell] + depth > level + THIN,
                _ => true,
            }
    });
    if !wet.contains(&true) {
        return None;
    }
    let velocity = run.velocities(index);
    let mut foam = [0; WATER_BLOCK_SAMPLES];
    for cell in 0..WATER_BLOCK_SAMPLES {
        if wet[cell] {
            let depth = block.depth[cell].max(0.05);
            let froude = velocity[cell].length() / (GRAVITY * depth).sqrt();
            let white = ((froude - 0.55) / 1.1).clamp(0.0, 1.0);
            foam[cell] = (white * 255.0) as u8;
        }
    }
    let surface = Box::new(std::array::from_fn(|cell| {
        if wet[cell] {
            block.bed[cell] + block.depth[cell]
        } else {
            f32::NEG_INFINITY
        }
    }));
    let bed = Box::new(std::array::from_fn(|cell| match block.held[cell] {
        Held::Still(level) | Held::Over(level) if !wet[cell] => level,
        _ => block.bed[cell],
    }));
    Some(Arc::new(WaterBlock {
        bed,
        flow: Some(WaterFlow {
            surface,
            velocity: Box::new(velocity.map(|velocity| velocity.to_array())),
            foam: Box::new(foam),
        }),
        shore: None,
    }))
}

pub(super) fn bound(surface: &mut WaterSurface) {
    let side = surface.block_side();
    let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for (at, block) in &surface.blocks {
        let Some(flow) = &block.flow else { continue };
        let (mut bottom, mut top) = (f32::INFINITY, f32::NEG_INFINITY);
        for (bed, height) in block.bed.iter().zip(flow.surface.iter()) {
            let wet = height.is_finite();
            bottom = bottom.min(if wet { *bed } else { f32::INFINITY });
            top = top.max(if wet { *height } else { f32::NEG_INFINITY });
        }
        if top.is_finite() {
            let low = at.as_vec2() * side;
            min = min.min(Vec3::new(low.x, bottom, low.y));
            max = max.max(Vec3::new(low.x + side, top, low.y + side));
        }
    }
    (surface.min, surface.max) = (min, max);
}

fn mean_height(surface: &WaterSurface) -> f32 {
    let mut places: Vec<IVec2> = surface.blocks.keys().copied().collect();
    places.sort_unstable_by_key(|at| (at.y, at.x));
    let flows = places
        .iter()
        .filter_map(|at| surface.blocks[at].flow.as_ref());
    let tops = flows.flat_map(|flow| flow.surface.iter().filter(|top| top.is_finite()));
    let (sum, count) = tops.fold((0.0f64, 0u32), |(sum, count), top| {
        (sum + f64::from(*top), count + 1)
    });
    (sum / f64::from(count.max(1))) as f32
}

fn surface(run: &Shallow) -> WaterSurface {
    let mut surface = WaterSurface::none(run.cell);
    surface.blocks = (0..run.blocks.len())
        .into_par_iter()
        .filter_map(|index| Some((run.blocks[index].at, seen(run, index)?)))
        .collect();
    bound(&mut surface);
    surface.level = mean_height(&surface);
    surface.falls = super::falls::find(&surface);
    surface
}

#[cfg(test)]
mod tests {
    use super::super::tests::land;
    use super::*;

    fn wet(run: &Shallow) -> Vec<bool> {
        let depths = run.blocks.iter().flat_map(|block| &block.depth);
        depths.map(|depth| *depth > 0.03).collect()
    }

    #[test]
    fn settled_river_preserves_course() {
        const HALF_WIDTH: f32 = 5.0;
        let bend = |z: f32| (z * 0.05).sin() * 14.0;
        let valley = |x: f32, z: f32| {
            (x * 0.12).powi(2) - z * 0.02 + (x * 0.11).sin() * (z * 0.07).cos() * 0.6
        };
        let ground = land(110, |x, z| {
            let across = (x - bend(z)) / HALF_WIDTH;
            valley(x, z) - 1.5 * (1.0 - across * across).max(0.0)
        });
        let mut low = f32::INFINITY;
        let points: Vec<RiverPoint> = (-22..=22)
            .map(|at| {
                let z = at as f32 * 4.0;
                low = low.min(valley(bend(z), z) - 0.1);
                RiverPoint {
                    position: Vec3::new(bend(z), low, z),
                    half_width: HALF_WIDTH,
                    depth: 1.5,
                }
            })
            .collect();
        let mut run = settle(&ground, &points, 1.5, &[]).unwrap();
        let before = wet(&run);
        let mut time = 0.0;
        while time < 120.0 {
            let step = run.longest_step();
            run.step(step);
            time += step;
        }
        let after = wet(&run);
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        let all = after.iter().filter(|wet| **wet).count();
        assert!(all > 500, "{all}");
        assert!(changed * 20 < all, "{changed} of {all}");
    }
}
