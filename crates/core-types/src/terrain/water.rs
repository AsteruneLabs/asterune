use std::sync::Arc;

use glam::{IVec2, Vec2, Vec3};
use rustc_hash::FxHashMap;

use super::TerrainDecodeError;
use super::field::TerrainField;

pub const WATER_BLOCK: i32 = 16;
pub const WATER_BLOCK_SAMPLES: usize = (WATER_BLOCK * WATER_BLOCK) as usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiverPoint {
    pub position: Vec3,
    pub half_width: f32,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceOptions {
    pub sea: f32,
    pub most: usize,
    pub least_land: f32,
}

impl Default for TraceOptions {
    fn default() -> Self {
        Self {
            sea: f32::MIN,
            most: 8,
            least_land: 20_000.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traced {
    pub rivers: Vec<TracedRiver>,
    pub lakes: Vec<TracedLake>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TracedRiver {
    pub points: Vec<Vec3>,
    pub widths: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TracedLake {
    pub surface: Vec3,
    pub depth: f32,
    pub area: f32,
    pub reach: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WaterOrder {
    Lake {
        seed: Vec3,
        reach: f32,
    },
    Sea {
        level: f32,
    },
    River {
        points: Arc<[RiverPoint]>,
        speed: f32,
        still: Vec<Arc<WaterSurface>>,
    },
}

impl WaterOrder {
    pub fn bounds(&self) -> (Vec3, Vec3) {
        match self {
            Self::Lake { seed, reach } => {
                let reach = Vec3::new(*reach, 0.0, *reach);
                (
                    (*seed - reach).with_y(f32::NEG_INFINITY),
                    (*seed + reach).with_y(seed.y + 1.0),
                )
            }
            Self::Sea { level } => (
                Vec3::NEG_INFINITY,
                Vec3::new(f32::INFINITY, level + 1.0, f32::INFINITY),
            ),
            Self::River { points, .. } => {
                let mut min = Vec3::INFINITY;
                let mut max = Vec3::NEG_INFINITY;
                for point in points.iter() {
                    let reach = Vec3::splat(point.half_width + river_margin(point.half_width));
                    min = min.min(point.position - reach);
                    max = max.max(point.position + reach);
                }
                (min.with_y(f32::NEG_INFINITY), max.with_y(f32::INFINITY))
            }
        }
    }
}

pub fn river_margin(half_width: f32) -> f32 {
    (half_width * 0.75).clamp(4.0, 16.0)
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaterFlow {
    pub surface: Box<[f32; WATER_BLOCK_SAMPLES]>,
    pub velocity: Box<[[f32; 2]; WATER_BLOCK_SAMPLES]>,
    pub foam: Box<[u8; WATER_BLOCK_SAMPLES]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaterBlock {
    pub bed: Box<[f32; WATER_BLOCK_SAMPLES]>,
    pub flow: Option<WaterFlow>,
    pub shore: Option<Box<[f32; WATER_BLOCK_SAMPLES]>>,
}

pub const FAR_FROM_SHORE: f32 = 200.0;
pub const SHORE_SPEED: f32 = 0.8;

pub const WATER_PAGE: i32 = WATER_BLOCK + 3;
pub const WATER_PAGE_SAMPLES: usize = (WATER_PAGE * WATER_PAGE) as usize;

const STEEP: f32 = 0.8;
const AROUND: [IVec2; 8] = [
    IVec2::X,
    IVec2::NEG_X,
    IVec2::Y,
    IVec2::NEG_Y,
    IVec2::ONE,
    IVec2::NEG_ONE,
    IVec2::new(1, -1),
    IVec2::new(-1, 1),
];

#[derive(Clone, Debug, PartialEq)]
pub struct WaterPage {
    pub height: [f32; WATER_PAGE_SAMPLES],
    pub flow: [[f32; 4]; WATER_PAGE_SAMPLES],
}

impl WaterPage {
    pub const NOWHERE: f32 = -8.0;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterPoint {
    pub surface: f32,
    pub bed: f32,
    pub velocity: Vec3,
    pub foam: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterFall {
    pub foot: Vec3,
    pub down: Vec3,
    pub half_width: f32,
    pub drop: f32,
    pub flow: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaterSurface {
    pub cell: f32,
    pub level: f32,
    pub endless: bool,
    pub blocks: FxHashMap<IVec2, Arc<WaterBlock>>,
    pub falls: Vec<WaterFall>,
    pub min: Vec3,
    pub max: Vec3,
}

pub trait LiveWater: Send + Sync {
    fn disturb(
        &mut self,
        field: &TerrainField,
        boxes: &[(Vec3, Vec3)],
        others: Option<&[Arc<WaterSurface>]>,
    );
    fn step(&mut self, field: &TerrainField, dt: f32) -> bool;
    fn is_resting(&self) -> bool;
    fn still(&self) -> Option<Arc<WaterSurface>>;
    fn running(&self) -> Arc<WaterSurface>;
    fn news(&mut self, most: usize) -> Option<Vec<u8>>;
    fn all(&self, most: usize) -> Vec<Vec<u8>>;
    fn take(&mut self, field: &TerrainField, bytes: &[u8]) -> Result<(), TerrainDecodeError>;
}

impl WaterSurface {
    pub fn none(cell: f32) -> Self {
        Self {
            cell,
            level: 0.0,
            endless: false,
            blocks: FxHashMap::default(),
            falls: Vec::new(),
            min: Vec3::INFINITY,
            max: Vec3::NEG_INFINITY,
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.endless && self.blocks.is_empty()
    }

    pub fn is_still(&self) -> bool {
        let block = self.blocks.values().next();
        block.is_none_or(|block| block.flow.is_none())
    }

    pub fn raycast(&self, origin: Vec3, direction: Vec3, reach: f32) -> Option<f32> {
        if self.is_empty() || direction.y >= 0.0 {
            return None;
        }
        let over = |t: f32| {
            let point = origin + direction * t;
            let water = self.at(point.x, point.z)?;
            Some(point.y - water.surface)
        };
        if self.is_still() {
            let t = (self.level - origin.y) / direction.y;
            return (0.0..=reach)
                .contains(&t)
                .then(|| over(t))
                .flatten()
                .map(|_| t);
        }
        let at_height = |y: f32| (y - origin.y) / direction.y;
        let mut end = at_height(self.min.y - 1.0).min(reach);
        let mut t = at_height(self.max.y + 1.0).max(0.0);
        for axis in [0, 2] {
            let (low, high) = (self.min[axis] - self.cell, self.max[axis] + self.cell);
            if direction[axis] == 0.0 {
                if !(low..=high).contains(&origin[axis]) {
                    return None;
                }
                continue;
            }
            let (a, b) = (
                (low - origin[axis]) / direction[axis],
                (high - origin[axis]) / direction[axis],
            );
            t = t.max(a.min(b));
            end = end.min(a.max(b));
        }
        let mut last: Option<(f32, Option<f32>)> = None;
        while t <= end {
            let here = over(t);
            if let Some(under) = here.filter(|over| *over <= 0.0)
                && let Some((before, above)) = last
            {
                return Some(match above {
                    Some(above) => before + (t - before) * above / (above - under),
                    None => t,
                });
            }
            last = here.is_none_or(|over| over > 0.0).then_some((t, here));
            let step = here.map_or(self.cell, |over| (over.abs() * 0.5).max(self.cell * 0.5));
            t = (t + step).max(t.next_up());
        }
        None
    }

    pub fn block_side(&self) -> f32 {
        WATER_BLOCK as f32 * self.cell
    }

    pub fn sample(&self, at: IVec2) -> Option<WaterPoint> {
        let side = IVec2::splat(WATER_BLOCK);
        let Some(block) = self.blocks.get(&at.div_euclid(side)) else {
            return self.endless.then_some(WaterPoint {
                surface: self.level,
                bed: f32::NEG_INFINITY,
                ..WaterPoint::default()
            });
        };
        let local = at.rem_euclid(side);
        let index = (local.y * WATER_BLOCK + local.x) as usize;
        let bed = block.bed[index];
        let point = match &block.flow {
            None => WaterPoint {
                surface: self.level,
                bed,
                ..WaterPoint::default()
            },
            Some(flow) => {
                let [x, z] = flow.velocity[index];
                WaterPoint {
                    surface: flow.surface[index],
                    bed,
                    velocity: Vec3::new(x, 0.0, z),
                    foam: f32::from(flow.foam[index]) / 255.0,
                }
            }
        };
        (point.surface > point.bed).then_some(point)
    }

    pub fn at(&self, x: f32, z: f32) -> Option<WaterPoint> {
        if x < self.min.x || x > self.max.x || z < self.min.z || z > self.max.z {
            return None;
        }
        let place = Vec2::new(x, z) / self.cell;
        let low = place.floor();
        let t = place - low;
        let low = low.as_ivec2();
        let mut sum = WaterPoint::default();
        let mut total = 0.0;
        for (step, weight) in [
            (IVec2::ZERO, (1.0 - t.x) * (1.0 - t.y)),
            (IVec2::X, t.x * (1.0 - t.y)),
            (IVec2::Y, (1.0 - t.x) * t.y),
            (IVec2::ONE, t.x * t.y),
        ] {
            if weight <= 0.0 {
                continue;
            }
            if let Some(point) = self.sample(low + step) {
                sum.surface += point.surface * weight;
                sum.bed += point.bed * weight;
                sum.velocity += point.velocity * weight;
                sum.foam += point.foam * weight;
                total += weight;
            }
        }
        (total >= 0.5).then(|| {
            let share = 1.0 / total;
            WaterPoint {
                surface: sum.surface * share,
                bed: sum.bed * share,
                velocity: sum.velocity * share,
                foam: sum.foam * share,
            }
        })
    }

    fn shore(&self, at: IVec2) -> f32 {
        let side = IVec2::splat(WATER_BLOCK);
        let local = at.rem_euclid(side);
        let block = self.blocks.get(&at.div_euclid(side));
        let times = block.and_then(|block| block.shore.as_ref());
        times.map_or(FAR_FROM_SHORE, |times| {
            times[(local.y * WATER_BLOCK + local.x) as usize]
        })
    }

    pub fn page(&self, block: IVec2) -> Option<WaterPage> {
        const PAST_SHORE: i32 = 3;
        const REACH: i32 = 2 + PAST_SHORE;
        const WIDE: i32 = WATER_BLOCK + 2 * REACH;
        const SAMPLES: usize = (WIDE * WIDE) as usize;
        let corner = block * WATER_BLOCK - REACH;
        let mut height = [f32::NAN; SAMPLES];
        let mut depth = [WaterPage::NOWHERE; SAMPLES];
        let mut flow = [[0.0f32; 3]; SAMPLES];
        let mut edges = [f32::NAN; SAMPLES];
        let mut beyond = [None; SAMPLES];
        let still = self.is_still();
        let mut any = false;
        for index in 0..SAMPLES {
            let at = corner + IVec2::new(index as i32 % WIDE, index as i32 / WIDE);
            if let Some(point) = self.sample(at) {
                height[index] = point.surface - self.level;
                depth[index] = point.surface - point.bed;
                flow[index] = [point.velocity.x, point.velocity.z, point.foam];
                if still {
                    flow[index][0] = self.shore(at);
                } else {
                    let fallen = self.fallen(at, point.surface);
                    if fallen > 0.0 {
                        flow[index][2] = 1.0 + fallen;
                        edges[index] = height[index] + fallen;
                    }
                }
                any = true;
            }
        }
        if !any {
            return None;
        }
        for round in 0..2 * WIDE {
            let (known, moves, above) = (height, flow, edges);
            let mut left = false;
            for index in 0..SAMPLES {
                if !known[index].is_nan() {
                    continue;
                }
                let (x, y) = (index as i32 % WIDE, index as i32 / WIDE);
                let (mut sum, mut count, mut time) = (0.0, 0.0, 0.0);
                let mut edge = f32::NAN;
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (x, y) = (x + dx, y + dy);
                    if (0..WIDE).contains(&x) && (0..WIDE).contains(&y) {
                        let beside = (y * WIDE + x) as usize;
                        if !known[beside].is_nan() {
                            sum += known[beside];
                            time += moves[beside][0];
                            count += 1.0;
                            edge = edge.max(above[beside]);
                        }
                    }
                }
                if count > 0.0 {
                    const INTO_GROUND: f32 = 0.05;
                    let on = sum / count;
                    let bed = self
                        .bed(corner + IVec2::new(x, y))
                        .map_or(on + 0.3, |bed| bed - self.level);
                    height[index] = on.min(bed - INTO_GROUND);
                    beyond[index] = Some((round, on));
                    if round < PAST_SHORE {
                        depth[index] = -(bed - height[index]).min(2.0);
                    }
                    if still {
                        flow[index][0] = time / count - self.cell / SHORE_SPEED;
                    } else if edge > on {
                        edges[index] = edge;
                        flow[index][2] = 1.0 + edge - height[index];
                        if round < PAST_SHORE {
                            depth[index] = -0.4 * (round + 1) as f32;
                        }
                    }
                } else {
                    left = true;
                }
            }
            if !left {
                break;
            }
        }
        let known = edges;
        for index in 0..SAMPLES {
            let (round, on) = beyond[index].unwrap_or((-1, height[index]));
            if still || round >= PAST_SHORE || !known[index].is_nan() {
                continue;
            }
            let at = IVec2::new(index as i32 % WIDE, index as i32 / WIDE);
            let up = AROUND
                .into_iter()
                .map(|step| (at + step, STEEP * step.as_vec2().length() * self.cell))
                .filter(|(at, _)| at.min_element() >= 0 && at.max_element() < WIDE)
                .map(|(at, steep)| ((at.y * WIDE + at.x) as usize, steep))
                .filter(|(up, steep)| height[*up] - on >= *steep)
                .max_by(|a, b| height[a.0].total_cmp(&height[b.0]));
            if let Some((up, _)) = up {
                let edge = height[up].max(known[up]);
                flow[index][2] = 1.0 + edge - height[index];
                if round >= 0 {
                    depth[index] = -0.4 * (round + 1) as f32;
                }
            }
        }
        let mut page = WaterPage {
            height: [0.0; WATER_PAGE_SAMPLES],
            flow: [[0.0; 4]; WATER_PAGE_SAMPLES],
        };
        for (index, (to, moves)) in page.height.iter_mut().zip(&mut page.flow).enumerate() {
            let (x, y) = (
                index as i32 % WATER_PAGE + REACH - 1,
                index as i32 / WATER_PAGE + REACH - 1,
            );
            let from = (y * WIDE + x) as usize;
            *to = height[from];
            let [x, z, foam] = flow[from];
            *moves = [x, z, foam, depth[from]];
        }
        page.flow
            .iter()
            .any(|[.., depth]| *depth > WaterPage::NOWHERE)
            .then_some(page)
    }

    fn fallen(&self, at: IVec2, surface: f32) -> f32 {
        const FARTHEST: usize = 11;
        let (mut at, mut top) = (at, surface);
        for _ in 0..FARTHEST {
            let up = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y]
                .into_iter()
                .filter_map(|step| Some((at + step, self.sample(at + step)?.surface)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, height)| height - top >= STEEP * self.cell);
            let Some((above, height)) = up else { break };
            (at, top) = (above, height);
        }
        top - surface
    }

    fn bed(&self, at: IVec2) -> Option<f32> {
        let side = IVec2::splat(WATER_BLOCK);
        let block = self.blocks.get(&at.div_euclid(side))?;
        let local = at.rem_euclid(side);
        Some(block.bed[(local.y * WATER_BLOCK + local.x) as usize]).filter(|bed| bed.is_finite())
    }

    pub fn bytes(&self) -> usize {
        self.blocks
            .values()
            .map(|block| {
                let flow = if block.flow.is_some() { 13 } else { 0 };
                WATER_BLOCK_SAMPLES * (4 + flow)
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(bed: impl Fn(i32) -> f32) -> Arc<WaterBlock> {
        let bed = std::array::from_fn(|index| bed(index as i32 % WATER_BLOCK));
        Arc::new(WaterBlock {
            bed: Box::new(bed),
            flow: None,
            shore: None,
        })
    }

    #[test]
    fn shore_tracks_bed_water_intersection() {
        let mut lake = WaterSurface {
            level: 5.0,
            min: Vec3::new(0.0, 0.0, 0.0),
            max: Vec3::new(15.0, 5.0, 15.0),
            ..WaterSurface::none(1.0)
        };
        lake.blocks.insert(IVec2::ZERO, block(|x| x as f32));
        let middle = lake.at(2.5, 3.0).unwrap();
        assert_eq!((middle.surface, middle.bed), (5.0, 2.5));
        assert!(lake.at(4.4, 3.0).is_some());
        assert!(lake.at(4.6, 3.0).is_none());
        assert!(lake.at(-1.0, 3.0).is_none());
    }

    #[test]
    fn pages_extend_just_past_shore() {
        let mut lake = WaterSurface {
            level: 5.0,
            min: Vec3::ZERO,
            max: Vec3::new(15.0, 5.0, 15.0),
            ..WaterSurface::none(1.0)
        };
        lake.blocks.insert(
            IVec2::ZERO,
            block(|x| if x < 14 { 1.0 } else { f32::INFINITY }),
        );
        let depth =
            |page: &WaterPage, x: i32| page.flow[((8 + 1) * WATER_PAGE + x + 1) as usize][3];
        let page = lake.page(IVec2::ZERO).unwrap();
        assert_eq!(depth(&page, 13), 4.0);
        assert!((-2.0..=0.0).contains(&depth(&page, 15)));
        let beside = lake.page(IVec2::X).unwrap();
        assert!((-2.0..=0.0).contains(&depth(&beside, 0)));
        assert_eq!(depth(&beside, 1), WaterPage::NOWHERE);
        assert!(lake.page(IVec2::new(2, 0)).is_none());
        assert!(beside.height.iter().all(|height| *height == 0.0));
    }

    #[test]
    fn pages_follow_descending_bank() {
        let bed = |x: i32| if x < 8 { 1.0 } else { -6.0 };
        let mut river = WaterSurface::none(1.0);
        river.blocks.insert(
            IVec2::ZERO,
            Arc::new(WaterBlock {
                flow: Some(WaterFlow {
                    surface: Box::new(std::array::from_fn(|index| {
                        if index as i32 % WATER_BLOCK < 8 {
                            2.0
                        } else {
                            f32::NEG_INFINITY
                        }
                    })),
                    velocity: Box::new([[0.0; 2]; WATER_BLOCK_SAMPLES]),
                    foam: Box::new([0; WATER_BLOCK_SAMPLES]),
                }),
                ..Arc::unwrap_or_clone(block(bed))
            }),
        );
        let page = river.page(IVec2::ZERO).unwrap();
        for (index, height) in page.height.iter().enumerate() {
            let (x, z) = (index as i32 % WATER_PAGE - 1, index as i32 / WATER_PAGE - 1);
            if (0..WATER_BLOCK).contains(&x) && (0..WATER_BLOCK).contains(&z) {
                let over = height - bed(x);
                assert_eq!(over > 0.0, x < 8, "{height} at {x}");
            }
        }
    }

    #[test]
    fn waterfall_wraps_corner() {
        let mut river = WaterSurface::none(1.0);
        let flow = WaterFlow {
            surface: Box::new(std::array::from_fn(|index| {
                let (x, z) = (index as i32 % WATER_BLOCK, index as i32 / WATER_BLOCK);
                if x < 8 && z < 8 { 10.0 } else { 2.0 }
            })),
            velocity: Box::new([[0.0; 2]; WATER_BLOCK_SAMPLES]),
            foam: Box::new([0; WATER_BLOCK_SAMPLES]),
        };
        river.blocks.insert(
            IVec2::ZERO,
            Arc::new(WaterBlock {
                flow: Some(flow),
                ..Arc::unwrap_or_clone(block(|_| 0.0))
            }),
        );
        let page = river.page(IVec2::ZERO).unwrap();
        let foam = |x: i32, z: i32| page.flow[((z + 1) * WATER_PAGE + x + 1) as usize][2];
        assert_eq!([(8, 4), (4, 8), (8, 8)].map(|(x, z)| foam(x, z)), [9.0; 3]);
        assert_eq!([(7, 7), (9, 9)].map(|(x, z)| foam(x, z)), [0.0; 2]);
    }

    #[test]
    fn waterfall_reaches_base_across_dry_sample() {
        let mut river = WaterSurface::none(1.0);
        let row = |index: usize| index as i32 / WATER_BLOCK;
        let flow = WaterFlow {
            surface: Box::new(std::array::from_fn(|index| match row(index) {
                ..8 => 10.0,
                8 => f32::NEG_INFINITY,
                _ => 2.0,
            })),
            velocity: Box::new([[0.0; 2]; WATER_BLOCK_SAMPLES]),
            foam: Box::new([0; WATER_BLOCK_SAMPLES]),
        };
        let bed = Box::new(std::array::from_fn(|index| match row(index) {
            8 => 20.0,
            _ => 0.0,
        }));
        let block = WaterBlock {
            bed,
            flow: Some(flow),
            shore: None,
        };
        river.blocks.insert(IVec2::ZERO, Arc::new(block));
        let page = river.page(IVec2::ZERO).unwrap();
        let foam = |z: i32| page.flow[((z + 1) * WATER_PAGE + 5) as usize][2];
        assert!(foam(8) > 1.0 && foam(9) > 1.0, "{} {}", foam(8), foam(9));
        assert_eq!([foam(7), foam(11)], [0.0; 2]);
    }

    #[test]
    fn page_reports_waterfall_height() {
        let surface = |x: i32| match x {
            ..14 => 10.0,
            14 => 8.0,
            15 => 6.0,
            16 => 4.0,
            _ => 2.0,
        };
        let mut river = WaterSurface::none(1.0);
        for block_x in 0..2 {
            let flow = WaterFlow {
                surface: Box::new(std::array::from_fn(|index| {
                    let (x, z) = (index as i32 % WATER_BLOCK, index as i32 / WATER_BLOCK);
                    if z < 12 {
                        surface(block_x * WATER_BLOCK + x)
                    } else {
                        f32::NEG_INFINITY
                    }
                })),
                velocity: Box::new([[0.0; 2]; WATER_BLOCK_SAMPLES]),
                foam: Box::new([0; WATER_BLOCK_SAMPLES]),
            };
            river.blocks.insert(
                IVec2::new(block_x, 0),
                Arc::new(WaterBlock {
                    flow: Some(flow),
                    ..Arc::unwrap_or_clone(block(|_| 0.0))
                }),
            );
        }
        for (block_x, along) in [(0, 10..=15), (1, 0..=5)] {
            let page = river.page(IVec2::new(block_x, 0)).unwrap();
            for x in along {
                let at = |z: i32| page.flow[((z + 1) * WATER_PAGE + x + 1) as usize];
                let foam = |z: i32| at(z)[2];
                let fallen = match block_x * WATER_BLOCK + x {
                    14 => 2.0,
                    15 => 4.0,
                    16 => 6.0,
                    17 => 8.0,
                    _ => 0.0,
                };
                let expected = if fallen > 0.0 { 1.0 + fallen } else { 0.0 };
                assert_eq!(foam(5), expected, "{block_x} {x}");
                assert_eq!(foam(12) > 1.0, fallen > 0.0, "beside {block_x} {x}");
                assert_eq!(at(12)[3] == -0.4, fallen > 0.0, "beside {block_x} {x}");
            }
        }
    }

    #[test]
    fn page_height_covers_all_samples() {
        let mut pond = WaterSurface::none(1.0);
        let mut bed = Box::new([f32::INFINITY; WATER_BLOCK_SAMPLES]);
        bed[0] = -1.0;
        pond.blocks.insert(
            IVec2::ZERO,
            Arc::new(WaterBlock {
                bed,
                flow: None,
                shore: None,
            }),
        );
        let page = pond.page(IVec2::ZERO).unwrap();
        assert!(page.height.iter().all(|height| height.is_finite()));
        assert!(
            page.flow
                .as_flattened()
                .iter()
                .all(|value| value.is_finite())
        );
    }

    #[test]
    fn unsampled_sea_defaults_to_wet() {
        let mut sea = WaterSurface {
            level: 2.0,
            endless: true,
            min: Vec3::NEG_INFINITY,
            max: Vec3::INFINITY,
            ..WaterSurface::none(4.0)
        };
        sea.blocks.insert(IVec2::ZERO, block(|_| f32::INFINITY));
        assert!(sea.at(20.0, 20.0).is_none());
        assert_eq!(sea.at(9_000.0, -3.0).unwrap().surface, 2.0);
    }
}
