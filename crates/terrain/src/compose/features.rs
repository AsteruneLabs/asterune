use asterune_core_types::terrain::features::{
    Feature, FeatureKind, Ribbon, RibbonMode, SOLID_REACH, Stamp, StampMode, Stretch,
};
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::shapes::Shape;
use glam::{IVec2, IVec3, Vec2, Vec2Swizzles, Vec3};

use super::Samples;
use crate::noise::Noise;

pub fn lay(field: &TerrainField, samples: &mut Samples) {
    let (min, max) = samples.bounds();
    for feature in field.features().over(min, max) {
        match &feature.kind {
            FeatureKind::Ribbon(ribbon) if ribbon.mode == RibbonMode::Paint => {}
            FeatureKind::Ribbon(ribbon) => lay_ribbon(samples, ribbon),
            FeatureKind::Stamp(_) => {}
            FeatureKind::Solid { shape, cut, blend } => {
                let (low, high) = feature.reach();
                lay_solid(samples, shape, *cut, *blend, low, high);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Near {
    pub height: f32,
    pub half_width: f32,
    pub depth: f32,
    pub away: f32,
    pub steep: f32,
}

impl Near {
    fn past(&self) -> f32 {
        self.away - self.half_width
    }
}

struct Place {
    near: Near,
    at: Vec2,
    way: Vec2,
    length: f32,
}

impl Place {
    fn on(stretch: &Stretch, column: Vec2) -> Self {
        let Stretch { from, to, .. } = stretch;
        let start = Vec2::new(from.position.x, from.position.z);
        let squared = stretch.along.length_squared();
        let t = if squared > 1e-8 {
            ((column - start).dot(stretch.along) / squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let at = start + stretch.along * t;
        Self {
            near: Near {
                height: mix(from.position.y, to.position.y),
                half_width: mix(from.half_width, to.half_width),
                depth: mix(from.depth, to.depth),
                away: column.distance(at),
                steep: stretch.steep,
            },
            at,
            way: stretch.way,
            length: stretch.length,
        }
    }

    fn shares(&self, other: &Self) -> f32 {
        let apart = self.at.distance(other.at).max(1e-3);
        let steep = smooth(((self.near.height - other.near.height).abs() / apart - 0.3) / 0.5);
        let turned = smooth((1.0 - self.way.dot(other.way)) / 0.06);
        1.0 - steep * (1.0 - turned)
    }
}

const SQUARE: f32 = 4.0;

pub struct Course<'r> {
    pub ribbon: &'r Ribbon,
    square: IVec2,
    near: Vec<Stretch>,
    places: Vec<Place>,
}

impl<'r> Course<'r> {
    pub fn new(ribbon: &'r Ribbon) -> Self {
        Self {
            ribbon,
            square: IVec2::MAX,
            near: Vec::new(),
            places: Vec::new(),
        }
    }

    pub fn nearest(&mut self, column: Vec2) -> Option<Near> {
        let square = (column / SQUARE).floor();
        if square.as_ivec2() != self.square {
            self.square = square.as_ivec2();
            let (low, high) = (square * SQUARE, (square + 1.0) * SQUARE);
            self.near.clear();
            self.ribbon.stretches_in(
                Vec3::new(low.x, f32::NEG_INFINITY, low.y),
                Vec3::new(high.x, f32::INFINITY, high.y),
                |stretch| self.near.push(*stretch),
            );
        }
        if self.near.is_empty() {
            return None;
        }
        self.places.clear();
        let places = self.near.iter().map(|stretch| Place::on(stretch, column));
        self.places.extend(places);
        let shoulder = self.ribbon.shoulder().max(0.0);
        let closer = |a, b| {
            let past = |place: &Place| place.near.past();
            if past(b) < past(a) { b } else { a }
        };
        let closest: &Place = self.places.iter().reduce(closer)?;
        let mut best = closest.near;
        if best.past() > shoulder {
            return None;
        }
        let band = 0.25 + best.away * 0.75;
        let mut sum = Vec3::ZERO;
        for place in &self.places {
            let near = place.near;
            let further = 1.0 - (near.past() - best.past()) / band;
            if further > 0.0 && near.past() < shoulder.max(1e-3) {
                let share = further * further * place.length * hold(&near, shoulder);
                sum += Vec3::new(near.height, near.depth, 1.0) * (share * closest.shares(place));
            }
        }
        if sum.z > 1e-6 {
            best.height = sum.x / sum.z;
            best.depth = sum.y / sum.z;
        }
        Some(best)
    }

    pub fn graded(&mut self, column: Vec2, height: f32) -> f32 {
        match self.nearest(column) {
            Some(near) => mix(height, near.height, hold(&near, self.ribbon.shoulder())),
            None => height,
        }
    }
}

pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn hold(near: &Near, shoulder: f32) -> f32 {
    let past = near.away - near.half_width;
    if past <= 0.0 {
        1.0
    } else if past >= shoulder {
        0.0
    } else {
        1.0 - smooth(past / shoulder)
    }
}

pub fn bed(near: &Near) -> f32 {
    let across = (near.away / near.half_width.max(0.01)).min(1.0);
    let across = across * across;
    near.height - near.depth * (1.0 - across * across)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    if t >= 1.0 { b } else { a + (b - a) * t }
}

fn lay_ribbon(samples: &mut Samples, ribbon: &Ribbon) {
    if ribbon.mode == RibbonMode::Tunnel {
        return lay_tunnel(samples, ribbon);
    }
    let mut course = Course::new(ribbon);
    each_column(samples, |column, ys, distances| {
        let Some(near) = course.nearest(column) else {
            return;
        };
        let hold = hold(&near, ribbon.shoulder());
        if hold <= 0.0 {
            return;
        }
        let target = if ribbon.mode == RibbonMode::Carve {
            bed(&near)
        } else {
            near.height
        };
        lay_height(ys, distances, |y, distance| {
            let to = y - target;
            let goal = match ribbon.mode {
                RibbonMode::Raise => distance.min(to),
                RibbonMode::Carve => distance.max(to),
                _ => to,
            };
            mix(distance, goal, hold)
        });
    });
}

fn lay_tunnel(samples: &mut Samples, ribbon: &Ribbon) {
    let (min, max) = samples.bounds();
    ribbon.stretches_in(min - SOLID_REACH, max + SOLID_REACH, |stretch| {
        let (a, b) = (&stretch.from, &stretch.to);
        let reach = a.half_width.max(b.half_width);
        let low = a.position.min(b.position) - Vec3::splat(reach + SOLID_REACH);
        let high = a.position.max(b.position) + Vec3::splat(reach + SOLID_REACH);
        each_in(samples, low, high, |point, distance| {
            let along = b.position - a.position;
            let t = ((point - a.position).dot(along) / along.length_squared().max(1e-8))
                .clamp(0.0, 1.0);
            let radius = mix(a.half_width, b.half_width, t);
            let bore = point.distance(a.position + along * t) - radius;
            *distance = distance.max(-bore);
        });
    });
}

#[derive(Clone, Copy)]
pub struct Laid<'f> {
    pub stamp: &'f Stamp,
    turn: Vec2,
}

impl<'f> Laid<'f> {
    pub fn new(stamp: &'f Stamp) -> Self {
        let forward = stamp.rotation * Vec3::Z;
        Self {
            stamp,
            turn: Vec2::new(forward.x, forward.z).normalize_or(Vec2::Y),
        }
    }
}

pub fn stamp_at(laid: &Laid, column: Vec2) -> Option<(f32, f32)> {
    let Laid { stamp, turn } = *laid;
    let from = column - Vec2::new(stamp.position.x, stamp.position.z);
    let local = Vec2::new(from.x * turn.y - from.y * turn.x, from.dot(turn));
    let half = Vec2::new(stamp.size.x, stamp.size.z) * 0.5;
    let unit = local / half.max(Vec2::splat(0.01));
    let out = unit.abs().max_element();
    let (wide, deep) = (
        stamp.picture.width() as usize,
        stamp.picture.depth() as usize,
    );
    if out >= 1.0 || wide == 0 {
        return None;
    }
    let hold = stamp_hold(stamp, out.max(unit.length() * 0.999).min(1.0));
    let at = (unit * 0.5 + 0.5) * Vec2::new((wide - 1) as f32, (deep - 1) as f32);
    let low = at.floor();
    let t = at - low;
    let (x, z) = (low.x as usize, low.y as usize);
    let sample =
        |x: usize, z: usize| stamp.picture.heights()[z.min(deep - 1) * wide + x.min(wide - 1)];
    let top = sample(x, z) + (sample(x + 1, z) - sample(x, z)) * t.x;
    let bottom = sample(x, z + 1) + (sample(x + 1, z + 1) - sample(x, z + 1)) * t.x;
    Some(((top + (bottom - top) * t.y) * stamp.size.y, hold))
}

fn stamp_hold(stamp: &Stamp, edge: f32) -> f32 {
    let fade = stamp.falloff.clamp(0.0, 1.0);
    if fade > 0.0 {
        1.0 - smooth((edge - (1.0 - fade)) / fade)
    } else {
        1.0
    }
}

pub fn stamped_range(laid: &Laid, min: Vec2, max: Vec2, from: (f32, f32)) -> (f32, f32) {
    let Laid { stamp, turn } = *laid;
    let middle = (min + max) * 0.5 - Vec2::new(stamp.position.x, stamp.position.z);
    let reach = (max - min) * 0.5;
    let local = Vec2::new(middle.x * turn.y - middle.y * turn.x, middle.dot(turn));
    let turn = turn.abs();
    let reach = Vec2::new(reach.dot(turn.yx()), reach.dot(turn));
    let half = (Vec2::new(stamp.size.x, stamp.size.z) * 0.5).max(Vec2::splat(0.01));
    let reach = reach / half + 1e-3;
    let (low, high) = (local / half - reach, local / half + reach);
    let nearest = low.max(-high).max(Vec2::ZERO);
    if nearest.max_element() >= 1.0 {
        return from;
    }
    let (wide, deep) = (stamp.picture.width(), stamp.picture.depth());
    let across = Vec2::new(wide as f32 - 1.0, deep as f32 - 1.0);
    let sample = |unit: Vec2| (unit.clamp(Vec2::NEG_ONE, Vec2::ONE) * 0.5 + 0.5) * across;
    let (first, last) = (sample(low).as_uvec2(), sample(high).as_uvec2() + 1);
    let Some(tall) = stamp.picture.range(first.into(), last.into()) else {
        return from;
    };
    let tall = (tall.0 * stamp.size.y, tall.1 * stamp.size.y);
    let tall = (tall.0.min(tall.1), tall.0.max(tall.1));
    let edge = |unit: Vec2| unit.max_element().max(unit.length() * 0.999).min(1.0);
    let farthest = low.abs().max(high.abs());
    let most = stamp_hold(stamp, edge(nearest));
    let least = if farthest.max_element() >= 1.0 {
        0.0
    } else {
        stamp_hold(stamp, edge(farthest))
    };
    let target = (stamp.position.y + tall.0, stamp.position.y + tall.1);
    let (bottom, top) = from;
    match stamp.mode {
        StampMode::Add => (
            bottom + (tall.0 * least).min(tall.0 * most),
            top + (tall.1 * least).max(tall.1 * most),
        ),
        StampMode::Raise => (
            mix(bottom, bottom.max(target.0), least),
            mix(top, top.max(target.1), most),
        ),
        StampMode::Lower => (
            mix(bottom, bottom.min(target.0), most),
            mix(top, top.min(target.1), least),
        ),
        StampMode::Replace => (
            mix(bottom, target.0, least).min(mix(bottom, target.0, most)),
            mix(top, target.1, least).max(mix(top, target.1, most)),
        ),
    }
}

pub fn stamped(laid: &Laid, column: Vec2, height: f32) -> f32 {
    let Some((tall, hold)) = stamp_at(laid, column) else {
        return height;
    };
    let stamp = laid.stamp;
    let target = stamp.position.y + tall;
    match stamp.mode {
        StampMode::Add => height + tall * hold,
        StampMode::Raise => mix(height, height.max(target), hold),
        StampMode::Lower => mix(height, height.min(target), hold),
        StampMode::Replace => mix(height, target, hold),
    }
}

fn lay_solid(samples: &mut Samples, shape: &Shape, cut: bool, blend: f32, low: Vec3, high: Vec3) {
    each_in(samples, low, high, |point, distance| {
        let solid = shape.distance(point);
        *distance = if cut {
            -join(-*distance, solid, blend)
        } else {
            join(*distance, solid, blend)
        };
    });
}

fn join(a: f32, b: f32, blend: f32) -> f32 {
    let nearest = a.min(b);
    if blend <= 0.0 {
        return nearest;
    }
    let close = (blend - (a - b).abs()).max(0.0) / blend;
    nearest - close * close * blend * 0.25
}

struct Rows {
    bottom: f32,
    step: f32,
    apart: usize,
    count: usize,
}

fn each_column(samples: &mut Samples, mut each: impl FnMut(Vec2, &Rows, &mut [f32])) {
    let step = samples.stride as f32 * super::QUARTER;
    let origin = samples.position(IVec3::ZERO);
    let rows = Rows {
        bottom: origin.y,
        step,
        apart: (samples.size.x * samples.size.z) as usize,
        count: samples.size.y as usize,
    };
    for z in 0..samples.size.z {
        for x in 0..samples.size.x {
            let column = Vec2::new(origin.x + x as f32 * step, origin.z + z as f32 * step);
            let start = (z * samples.size.x + x) as usize;
            each(column, &rows, &mut samples.distance[start..]);
        }
    }
}

fn lay_height(rows: &Rows, distances: &mut [f32], to: impl Fn(f32, f32) -> f32) {
    for row in 0..rows.count {
        let slot = &mut distances[row * rows.apart];
        let y = rows.bottom + row as f32 * rows.step;
        *slot = to(y, *slot);
    }
}

fn each_in(samples: &mut Samples, low: Vec3, high: Vec3, mut each: impl FnMut(Vec3, &mut f32)) {
    let step = samples.stride as f32 * super::QUARTER;
    let origin = samples.position(IVec3::ZERO);
    let from = ((low - origin) / step).ceil().max(Vec3::ZERO).as_ivec3();
    let to = ((high - origin) / step)
        .floor()
        .min(samples.size.as_vec3() - 1.0)
        .as_ivec3();
    for y in from.y..=to.y {
        for z in from.z..=to.z {
            let start = samples.index(IVec3::new(0, y, z));
            for x in from.x..=to.x {
                let point = samples.position(IVec3::new(x, y, z));
                each(point, &mut samples.distance[start + x as usize]);
            }
        }
    }
}

const EDGE_FADE: f32 = 0.35;

const BED: f32 = 1.0;
const BANK: f32 = 1.6;

pub struct Layer<'f> {
    pub material: u8,
    of: Of<'f>,
}

enum Of<'f> {
    Tunnel(&'f Ribbon),
    Ribbon(Course<'f>),
    Solid(&'f Shape),
    Nothing,
}

impl<'f> Layer<'f> {
    pub fn new(feature: &'f Feature) -> Self {
        Self {
            material: feature.material,
            of: match &feature.kind {
                FeatureKind::Ribbon(ribbon) if ribbon.mode == RibbonMode::Tunnel => {
                    Of::Tunnel(ribbon)
                }
                FeatureKind::Ribbon(ribbon) => Of::Ribbon(Course::new(ribbon)),
                FeatureKind::Solid { shape, .. } => Of::Solid(shape),
                FeatureKind::Stamp(_) => Of::Nothing,
            },
        }
    }

    pub fn hold(&mut self, point: Vec3, across: f32, noise: &Noise) -> f32 {
        let column = Vec2::new(point.x, point.z);
        match &mut self.of {
            Of::Tunnel(ribbon) => {
                const PAST: f32 = 0.5;
                let mut inside = false;
                ribbon.stretches_in(
                    point - PAST,
                    point + PAST,
                    |Stretch { from, to, .. }| {
                        let along = to.position - from.position;
                        let t = ((point - from.position).dot(along)
                            / along.length_squared().max(1e-8))
                        .clamp(0.0, 1.0);
                        let radius = mix(from.half_width, to.half_width, t);
                        inside |= point.distance(from.position + along * t) < radius + PAST;
                    },
                );
                f32::from(u8::from(inside))
            }
            Of::Ribbon(course) => {
                let Some(near) = course.nearest(column) else {
                    return 0.0;
                };
                let mode = course.ribbon.mode;
                let reach = match mode {
                    RibbonMode::Paint => (point.y - near.height).abs() <= near.depth.max(0.5),
                    RibbonMode::Carve => {
                        let under = bed(&near) - BED - near.steep;
                        (under..=near.height + 0.5).contains(&point.y)
                    }
                    _ => true,
                };
                if !reach {
                    return 0.0;
                }
                let ribbon = course.ribbon;
                let soft = EDGE_FADE.max(near.half_width * ribbon.softness());
                let fade = across.max(soft);
                let inward = (soft * 0.5 - ribbon.shoulder().max(EDGE_FADE * 0.5)).max(0.0);
                let wander = match mode {
                    RibbonMode::Carve => near.half_width.min(BANK),
                    _ => near.half_width * ribbon.breakup(),
                };
                let ragged = if wander > 0.0 {
                    let wander =
                        wander * (noise.perlin2(column / 7.3) + 0.5 * noise.perlin2(column / 2.1));
                    if mode == RibbonMode::Carve {
                        wander
                    } else {
                        wander.min((ribbon.shoulder() - soft * 0.5).max(0.0))
                    }
                } else {
                    0.0
                };
                ((near.half_width - inward + ragged - near.away) / fade + 0.5).clamp(0.0, 1.0)
            }
            Of::Solid(shape) => f32::from(u8::from(shape.distance(point).abs() <= 0.5)),
            Of::Nothing => 0.0,
        }
    }
}
