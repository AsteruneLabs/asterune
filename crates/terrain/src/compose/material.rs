use asterune_core_types::terrain::features::{FeatureKind, RibbonMode};
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{
    self, BRICK_CELLS, BRICK_LEVELS, BRICK_SIDE, Brick, HEIGHT_CELL, HeightSample, KEEP_MATERIAL,
    OFFSET_CELL, TILE_SIDE,
};
use asterune_core_types::terrain::{MaterialRule, Palette, TerrainMaterial};
use glam::{IVec2, IVec3, Vec2, Vec3, Vec3Swizzles};

use super::PER_METRE;
use super::columns::HeightSampler;
use super::features::{Course, Laid, Layer, stamp_at};
use crate::noise::Noise;

const CRUST: f32 = 0.75;
const CRUST_FADE: f32 = 0.3;
const ROUND: [IVec2; 8] = [
    IVec2::NEG_X,
    IVec2::X,
    IVec2::NEG_Y,
    IVec2::Y,
    IVec2::NEG_ONE,
    IVec2::new(1, -1),
    IVec2::new(-1, 1),
    IVec2::ONE,
];
const KNOWN_SIDE: i32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    parts: [(u8, f32); Self::MOST],
}

impl Default for Mix {
    fn default() -> Self {
        Self {
            parts: [(KEEP_MATERIAL, 0.0); Self::MOST],
        }
    }
}

impl Mix {
    const MOST: usize = 6;

    pub fn of(material: u8) -> Self {
        let mut mix = Self::default();
        mix.add(material, 1.0);
        mix
    }

    pub fn add(&mut self, material: u8, amount: f32) {
        if amount <= 0.0 {
            return;
        }
        let known = self
            .parts
            .iter()
            .position(|(known, held)| *known == material || *held == 0.0);
        if let Some(at) = known {
            self.parts[at] = (material, self.parts[at].1 + amount);
            return;
        }
        let least = self
            .parts
            .iter_mut()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("there are some");
        if least.1 < amount {
            *least = (material, amount);
        }
    }

    pub fn parts(&self) -> impl Iterator<Item = (u8, f32)> + '_ {
        self.parts.iter().copied().filter(|(_, held)| *held > 0.0)
    }

    pub fn amount(&self, material: u8) -> f32 {
        self.parts()
            .find(|(known, _)| *known == material)
            .map_or(0.0, |(_, held)| held)
    }

    pub fn heaviest(&self) -> u8 {
        self.parts()
            .reduce(|best, part| {
                let more = part.1 > best.1 || (part.1 == best.1 && part.0 < best.0);
                if more { part } else { best }
            })
            .map_or(0, |(material, _)| material)
    }

    fn add_all(&mut self, other: &Self, amount: f32) {
        for (material, held) in other.parts() {
            self.add(material, held * amount);
        }
    }

    fn lay_over(&mut self, material: u8, hold: f32) {
        for (_, held) in &mut self.parts {
            *held *= 1.0 - hold;
        }
        self.add(material, hold);
    }

    fn lay(&mut self, rule: &MaterialRule, hold: f32) {
        let mut taken = 0.0;
        for (material, held) in &mut self.parts {
            let under = rule.over.is_empty() || rule.over.iter().any(|m| m.index() == *material);
            if under {
                taken += *held * hold;
                *held *= 1.0 - hold;
            }
        }
        self.add(rule.material.index(), taken);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ground {
    pub mix: Mix,
    pub flow: f32,
    pub sediment: f32,
}

impl Ground {
    pub fn material(&self) -> u8 {
        self.mix.heaviest()
    }
}

#[derive(Clone, Copy)]
struct Place {
    at: IVec2,
    ground: Option<(Ground, u8)>,
}

type BrickAt<'f> = (IVec3, Option<&'f Brick>);

pub(super) struct Landscape<'f> {
    palette: &'f Palette,
    heights: HeightSampler<'f>,
    stamps: Vec<(Laid<'f>, u8)>,
    around: bool,
    known: Vec<Place>,
    noise: Noise,
}

pub struct Materials<'f> {
    field: &'f TerrainField,
    land: Landscape<'f>,
    features: Vec<Layer<'f>>,
    grades: Vec<Course<'f>>,
    bricks: bool,
    cut: bool,
    last: [[Option<BrickAt<'f>>; BRICK_LEVELS]; 2],
}

impl<'f> Materials<'f> {
    pub fn new(field: &'f TerrainField, min: Vec3, max: Vec3) -> Self {
        let features = field.features().over(min - Vec3::ONE, max + Vec3::ONE);
        let features = features
            .into_iter()
            .filter(|feature| feature.material != KEEP_MATERIAL)
            .filter(|feature| !matches!(feature.kind, FeatureKind::Stamp(_)))
            .filter(|feature| {
                let (low, high) = feature.bounds();
                low.cmple(max + Vec3::ONE).all() && high.cmpge(min - Vec3::ONE).all()
            })
            .map(Layer::new)
            .collect();
        let grades = field.features().over(min, max).into_iter();
        let grades = grades
            .filter_map(|feature| match &feature.kind {
                FeatureKind::Ribbon(ribbon) if ribbon.mode == RibbonMode::Flatten => {
                    Some(Course::new(ribbon))
                }
                _ => None,
            })
            .collect();
        let bricks = !field.bricks_in(min - Vec3::ONE, max + Vec3::ONE).is_empty();
        let gaps = || {
            let tile = |at: f32| (at / TILE_SIDE as f32).floor() as i32;
            (tile(min.z - 1.0)..=tile(max.z + 1.0)).any(|z| {
                (tile(min.x - 1.0)..=tile(max.x + 1.0))
                    .any(|x| field.height_tile(x, z).is_none_or(|tile| tile.has_gaps()))
            })
        };
        let cut = bricks || !field.features().is_empty() || gaps();
        let mut land = Landscape::new(field, min.xz(), max.xz());
        land.around = cut;
        Self {
            field,
            land,
            features,
            grades,
            bricks,
            cut,
            last: Default::default(),
        }
    }

    pub fn at(&mut self, point: Vec3, across: f32) -> Ground {
        let mut mix = Mix::default();
        let mut rest = self.lay_bricks(tiles::Layer::Over, point, 1.0, &mut mix);
        for feature in self.features.iter_mut().rev() {
            if rest <= 0.0 {
                break;
            }
            let held = rest * feature.hold(point, across, &self.land.noise);
            mix.add(feature.material, held);
            rest -= held;
        }
        rest = self.lay_bricks(tiles::Layer::Under, point, rest, &mut mix);
        let landscape = self.landscape(point, across);
        mix.add_all(&landscape.mix, rest);
        Ground { mix, ..landscape }
    }

    fn lay_bricks(
        &mut self,
        layer: tiles::Layer,
        point: Vec3,
        mut rest: f32,
        mix: &mut Mix,
    ) -> f32 {
        if !self.bricks {
            return rest;
        }
        for level in 0..BRICK_LEVELS {
            if rest <= 1e-3 {
                return 0.0;
            }
            let at = point / BRICK_CELLS[level];
            let low = at.floor();
            let part = at - low;
            let low = low.as_ivec3();
            let mut held = 0.0;
            for corner in 0..8 {
                let corner = IVec3::new(corner & 1, corner >> 1 & 1, corner >> 2);
                let share = Vec3::select(corner.cmpeq(IVec3::ONE), part, 1.0 - part);
                let share = share.element_product();
                if share <= 0.0 {
                    continue;
                }
                let sample = low + corner;
                let place = sample.div_euclid(IVec3::splat(BRICK_SIDE));
                let last = &mut self.last[layer as usize][level];
                let brick = match last {
                    Some((known, brick)) if *known == place => *brick,
                    _ => {
                        let brick = self.field.brick(layer, level, place).map(|brick| &**brick);
                        *last = Some((place, brick));
                        brick
                    }
                };
                let Some(brick) = brick else { continue };
                let local = sample.rem_euclid(IVec3::splat(BRICK_SIDE));
                let material = brick.material[Brick::index(local)];
                if material != KEEP_MATERIAL {
                    mix.add(material, share * rest);
                    held += share;
                }
            }
            rest *= 1.0 - held;
        }
        rest
    }

    fn landscape(&mut self, point: Vec3, across: f32) -> Ground {
        let mut column = Vec2::new(point.x, point.z);
        if self.cut {
            column = self.land.on_land(column, across);
        }
        let mut out = Ground::default();
        let mut under = Mix::default();
        let mut total = 0.0;
        taps(column, HEIGHT_CELL, across, |at, share| {
            if let Some((ground, below)) = self.land.place(at) {
                out.mix.add_all(&ground.mix, share);
                under.add(below, share);
                out.flow += ground.flow * share;
                out.sediment += ground.sediment * share;
                total += share;
            }
        });
        if total <= 0.0 {
            return Ground {
                mix: Mix::of(0),
                ..Ground::default()
            };
        }
        let whole = |mix: &mut Mix| {
            for (_, held) in &mut mix.parts {
                *held /= total;
            }
        };
        whole(&mut out.mix);
        whole(&mut under);
        out.flow /= total;
        out.sediment /= total;
        let mut painted = Mix::default();
        let mut bare = 0.0;
        taps(column, OFFSET_CELL, across, |at, share| {
            let tile = at.div_euclid(IVec2::splat(TILE_SIDE));
            let local = at.rem_euclid(IVec2::splat(TILE_SIDE));
            let paint = self
                .land
                .heights
                .offset_tile(tile.x, tile.y)
                .map_or(KEEP_MATERIAL, |tile| {
                    tile.paint[(local.y * TILE_SIDE + local.x) as usize]
                });
            if paint == KEEP_MATERIAL {
                bare += share;
            } else {
                painted.add(paint, share);
            }
        });
        if bare < 1.0 {
            painted.add_all(&out.mix, bare);
            out.mix = painted;
        }
        if self.cut {
            let height = self.land.heights.height_at(column.x, column.y);
            let height = if height.is_nan() {
                self.land
                    .nearest(column.round().as_ivec2())
                    .map_or(f32::NAN, |sample| sample.height)
            } else {
                height
            };
            let height = self.grades.iter_mut().fold(height, |height, course| {
                height.min(course.graded(column, height))
            });
            let into = self.land.depth_in_ground(column, height - point.y);
            let deep = ((into - CRUST) / CRUST_FADE + 0.5).clamp(0.0, 1.0);
            if deep > 0.0 {
                under.parts.iter_mut().for_each(|(_, held)| *held *= deep);
                under.add_all(&out.mix, 1.0 - deep);
                out.mix = under;
            }
        }
        out
    }
}

impl<'f> Landscape<'f> {
    pub(super) fn new(field: &'f TerrainField, min: Vec2, max: Vec2) -> Self {
        let wide = (max - min).max_element();
        let round = 8.0 + wide / 8.0;
        let (low, high) = (min - round, max + round);
        let nowhere = Place {
            at: IVec2::MAX,
            ground: None,
        };
        let many = wide > 4.0;
        let heights = HeightSampler::new(field);
        Self {
            palette: field.palette(),
            heights: if many { heights.remembering() } else { heights },
            stamps: field
                .features()
                .over(
                    Vec3::new(low.x, f32::NEG_INFINITY, low.y),
                    Vec3::new(high.x, f32::INFINITY, high.y),
                )
                .into_iter()
                .filter_map(|feature| match &feature.kind {
                    FeatureKind::Stamp(stamp) => Some((Laid::new(stamp), feature.material)),
                    _ => None,
                })
                .collect(),
            around: false,
            known: if many {
                vec![nowhere; (KNOWN_SIDE * KNOWN_SIDE) as usize]
            } else {
                Vec::new()
            },
            noise: Noise::new(0x7e44a1),
        }
    }

    fn depth_in_ground(&mut self, column: Vec2, down: f32) -> f32 {
        const EITHER: f32 = 0.5;
        if down <= CRUST - CRUST_FADE {
            return down;
        }
        let mut rise = |step: Vec2| {
            let mut height = |at: Vec2| self.heights.height_at(at.x, at.y);
            let rise = height(column + step) - height(column - step);
            if rise.is_nan() { 0.0 } else { rise }
        };
        let rise = Vec2::new(rise(Vec2::X * EITHER), rise(Vec2::Y * EITHER));
        let level = 1.0 / (1.0 + rise.length_squared()).sqrt();
        let rugged = self.ruggedness(column.round().as_ivec2());
        down * level - super::rugged::reach(rugged, level)
    }

    pub(super) fn ruggedness(&mut self, at: IVec2) -> f32 {
        let Some((ground, _)) = self.place(at) else {
            return 0.0;
        };
        ground
            .mix
            .parts()
            .filter_map(|(material, held)| {
                let material = TerrainMaterial::from_index(material)?;
                Some(self.palette.ruggedness(material) * held)
            })
            .sum()
    }

    fn sample(&mut self, at: IVec2) -> Option<HeightSample> {
        let tile = at.div_euclid(IVec2::splat(TILE_SIDE));
        let local = at.rem_euclid(IVec2::splat(TILE_SIDE));
        let sample = self
            .heights
            .height_tile(tile.x, tile.y)?
            .get((local.y * TILE_SIDE + local.x) as usize);
        sample.is_ground().then_some(sample)
    }

    fn nearest(&mut self, at: IVec2) -> Option<HeightSample> {
        let ways = if self.around { &ROUND[..] } else { &[] };
        self.sample(at)
            .or_else(|| ways.iter().find_map(|step| self.sample(at + *step)))
    }

    fn on_land(&mut self, column: Vec2, reach: f32) -> Vec2 {
        let at = column.round().as_ivec2();
        if self.nearest(at).is_some() {
            return column;
        }
        (2..=reach.ceil() as i32)
            .flat_map(|far| ROUND.map(|way| at + way * far))
            .find(|at| self.sample(*at).is_some())
            .map_or(column, |at| at.as_vec2())
    }

    fn place(&mut self, at: IVec2) -> Option<(Ground, u8)> {
        let slot = at.rem_euclid(IVec2::splat(KNOWN_SIDE));
        let slot = (slot.y * KNOWN_SIDE + slot.x) as usize;
        if let Some(known) = self.known.get(slot)
            && known.at == at
        {
            return known.ground;
        }
        let ground = self.nearest(at).map(|sample| {
            let mut ground = Ground {
                mix: Mix::of(sample.surface),
                flow: f32::from(sample.traits.flow) / 255.0,
                sediment: f32::from(sample.traits.sediment) / 255.0,
            };
            let mut under = sample.under;
            if !self.palette.rules.is_empty() || !self.stamps.is_empty() {
                self.cover(at, sample.height, &mut ground, &mut under);
            }
            (ground, under)
        });
        if let Some(known) = self.known.get_mut(slot) {
            *known = Place { at, ground };
        }
        ground
    }

    fn cover(&mut self, at: IVec2, bare: f32, ground: &mut Ground, under: &mut u8) {
        let mut height = |step: IVec2| {
            let at = (at + step) * PER_METRE;
            self.heights.height(at.x, at.y)
        };
        let here = height(IVec2::ZERO);
        let here = if here.is_nan() { bare } else { here };
        let mut rise = |step: IVec2| {
            let (low, high) = (height(-step), height(step));
            match (low.is_nan(), high.is_nan()) {
                (false, false) => (high - low) * 0.5,
                (true, false) => high - here,
                (false, true) => here - low,
                (true, true) => 0.0,
            }
        };
        let slope = Vec2::new(rise(IVec2::X), rise(IVec2::Y))
            .length()
            .atan()
            .to_degrees();
        let place = at.as_vec2();
        let mut wander = None;
        for (laid, material) in &self.stamps {
            let Some((_, hold)) = stamp_at(laid, place).filter(|(_, hold)| *hold > 0.0) else {
                continue;
            };
            ground.flow *= 1.0 - hold;
            ground.sediment *= 1.0 - hold;
            if *material == KEEP_MATERIAL {
                continue;
            }
            let bare_from = laid.stamp.bare_from;
            let shift = 5.0 * *wander.get_or_insert_with(|| wandering(&self.noise, place));
            let bare = within(slope, Some([bare_from, SLOPES.1]), SLOPES, 8.0, shift);
            let laid = if bare_from <= 0.0 { hold } else { hold * bare };
            ground.mix.lay_over(*material, laid);
            if laid >= 0.5 {
                *under = *material;
            }
        }
        for rule in &self.palette.rules {
            let shift = if rule.breakup > 0.0 {
                rule.breakup * *wander.get_or_insert_with(|| wandering(&self.noise, place))
            } else {
                0.0
            };
            let soft = rule.softness.clamp(0.0, 1.0);
            let hold = within(slope, rule.slope, SLOPES, 12.0 * soft, 14.0 * shift)
                * within(here, rule.height, HEIGHTS, 16.0 * soft, 24.0 * shift)
                * within(ground.flow, rule.flow, SHARES, 0.3 * soft, 0.3 * shift)
                * within(
                    ground.sediment,
                    rule.sediment,
                    SHARES,
                    0.3 * soft,
                    0.3 * shift,
                );
            if hold > 0.0 {
                ground.mix.lay(rule, hold);
            }
        }
    }
}

fn wandering(noise: &Noise, place: Vec2) -> f32 {
    noise.perlin2(place / 23.0) + 0.7 * noise.perlin2(place / 6.1)
}

const SLOPES: (f32, f32) = (0.0, 90.0);
const HEIGHTS: (f32, f32) = (f32::NEG_INFINITY, f32::INFINITY);
const SHARES: (f32, f32) = (0.0, 1.0);

fn within(value: f32, range: Option<[f32; 2]>, scale: (f32, f32), fade: f32, shift: f32) -> f32 {
    let Some([low, high]) = range else { return 1.0 };
    let value = value + shift;
    let fade = fade.max(1e-3);
    let step = |past: f32| {
        let t = (past / fade + 0.5).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let above = if low <= scale.0 {
        1.0
    } else {
        step(value - low)
    };
    let below = if high >= scale.1 {
        1.0
    } else {
        step(high - value)
    };
    above * below
}

fn taps(at: Vec2, cell: f32, across: f32, mut tap: impl FnMut(IVec2, f32)) {
    let at = at / cell;
    let wide = across / cell;
    if wide <= 1.0 {
        let low = at.floor();
        let part = at - low;
        let low = low.as_ivec2();
        for (z, share_z) in [(0, 1.0 - part.y), (1, part.y)] {
            for (x, share_x) in [(0, 1.0 - part.x), (1, part.x)] {
                if share_x * share_z > 0.0 {
                    tap(low + IVec2::new(x, z), share_x * share_z);
                }
            }
        }
        return;
    }
    let count = (wide.ceil() as i32).min(4);
    for z in 0..count {
        for x in 0..count {
            let part = (Vec2::new(x as f32, z as f32) + 0.5) / count as f32 - 0.5;
            tap(
                (at + part * wide).round().as_ivec2(),
                1.0 / (count * count) as f32,
            );
        }
    }
}
