use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};
use rustc_hash::FxHashMap;

use super::boxes::BoxRow;
use super::picture::Picture;
use super::shapes::Shape;
use super::tiles::KEEP_MATERIAL;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RibbonMode {
    Flatten,
    Raise,
    Carve,
    Tunnel,
    Paint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonPoint {
    pub position: Vec3,
    pub half_width: f32,
    pub depth: f32,
}

#[derive(Clone, Debug)]
pub struct Ribbon {
    pub mode: RibbonMode,
    points: Arc<[RibbonPoint]>,
    shoulder: f32,
    softness: f32,
    breakup: f32,
    stretches: Arc<[Stretch]>,
    boxes: Arc<BoxRow>,
    bounds: (Vec3, Vec3),
}

#[derive(Clone, Copy, Debug)]
pub struct Stretch {
    pub from: RibbonPoint,
    pub to: RibbonPoint,
    pub along: Vec2,
    pub way: Vec2,
    pub length: f32,
    pub steep: f32,
}

impl Stretch {
    fn new(from: RibbonPoint, to: RibbonPoint) -> Self {
        let along =
            Vec2::new(to.position.x, to.position.z) - Vec2::new(from.position.x, from.position.z);
        let length = along.length();
        Self {
            from,
            to,
            along,
            way: along.normalize_or_zero(),
            length,
            steep: (to.position.y - from.position.y).abs() / length.max(1e-3),
        }
    }
}

impl PartialEq for Ribbon {
    fn eq(&self, other: &Self) -> bool {
        self.mode == other.mode
            && self.shoulder == other.shoulder
            && self.softness == other.softness
            && self.breakup == other.breakup
            && (Arc::ptr_eq(&self.points, &other.points) || self.points == other.points)
    }
}

impl Ribbon {
    pub fn new(mode: RibbonMode, points: Arc<[RibbonPoint]>, shoulder: f32) -> Self {
        let past = shoulder.max(0.0);
        let boxes = points.windows(2).map(|pair| {
            let reach = Vec3::splat(pair[0].half_width.max(pair[1].half_width) + past);
            let (a, b) = (pair[0].position, pair[1].position);
            (a.min(b) - reach, a.max(b) + reach)
        });
        let nothing = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        let mut bounds = points.iter().fold(nothing, |(min, max), point| {
            let reach = Vec3::splat(point.half_width + past);
            (
                min.min(point.position - reach),
                max.max(point.position + reach),
            )
        });
        if mode != RibbonMode::Tunnel && bounds.0.x <= bounds.1.x {
            bounds.0.y = f32::NEG_INFINITY;
            bounds.1.y = f32::INFINITY;
        }
        let pairs = points.windows(2);
        Self {
            stretches: pairs.map(|pair| Stretch::new(pair[0], pair[1])).collect(),
            boxes: Arc::new(BoxRow::new(boxes)),
            bounds,
            mode,
            points,
            shoulder,
            softness: 0.0,
            breakup: 0.0,
        }
    }

    pub fn worn(mut self, softness: f32, breakup: f32) -> Self {
        self.softness = softness.clamp(0.0, 1.0);
        self.breakup = breakup.clamp(0.0, 1.0);
        self
    }

    pub fn softness(&self) -> f32 {
        self.softness
    }

    pub fn breakup(&self) -> f32 {
        self.breakup
    }

    pub fn points(&self) -> &[RibbonPoint] {
        &self.points
    }

    pub fn shoulder(&self) -> f32 {
        self.shoulder
    }

    pub fn stretches_in(&self, min: Vec3, max: Vec3, mut f: impl FnMut(&Stretch)) {
        self.boxes.meeting(min, max, |at| f(&self.stretches[at]));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StampMode {
    Add,
    Raise,
    Lower,
    Replace,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Landform {
    Hill,
    Mountain,
    Ridge,
    Mesa,
    Crater,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub mode: StampMode,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub picture: Picture,
    pub falloff: f32,
    pub bare_from: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FeatureKind {
    Ribbon(Ribbon),
    Stamp(Stamp),
    Solid { shape: Shape, cut: bool, blend: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub owner: u64,
    pub stamp: u64,
    pub order: i32,
    pub material: u8,
    pub kind: FeatureKind,
}

pub const SOLID_REACH: f32 = 4.0;

impl Feature {
    pub fn new(owner: u64, kind: FeatureKind) -> Self {
        Self {
            owner,
            stamp: 0,
            order: 0,
            material: KEEP_MATERIAL,
            kind,
        }
    }

    pub fn reach(&self) -> (Vec3, Vec3) {
        let past = match &self.kind {
            FeatureKind::Ribbon(ribbon) if ribbon.mode == RibbonMode::Tunnel => SOLID_REACH,
            FeatureKind::Solid { .. } => SOLID_REACH,
            _ => 0.0,
        };
        let (min, max) = self.bounds();
        (min - Vec3::splat(past), max + Vec3::splat(past))
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        match &self.kind {
            FeatureKind::Ribbon(ribbon) => ribbon.bounds,
            FeatureKind::Stamp(stamp) => {
                let reach = Vec2::new(stamp.size.x, stamp.size.z).length() * 0.5;
                (
                    Vec3::new(
                        stamp.position.x - reach,
                        f32::NEG_INFINITY,
                        stamp.position.z - reach,
                    ),
                    Vec3::new(
                        stamp.position.x + reach,
                        f32::INFINITY,
                        stamp.position.z + reach,
                    ),
                )
            }
            FeatureKind::Solid { shape, blend, .. } => {
                let (min, max) = shape.bounds();
                (min - Vec3::splat(*blend), max + Vec3::splat(*blend))
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Features {
    laid: Box<[Feature]>,
    reaches: BoxRow,
    places: Box<[u32]>,
}

impl std::ops::Deref for Features {
    type Target = [Feature];

    fn deref(&self) -> &[Feature] {
        &self.laid
    }
}

impl PartialEq for Features {
    fn eq(&self, other: &Self) -> bool {
        self.laid == other.laid
    }
}

fn along_curve(at: Vec2) -> u32 {
    let spread = |axis: f32| {
        let mut bits = ((axis / 16.0) as i32 + 0x8000).clamp(0, 0xffff) as u32;
        for (shift, mask) in [
            (8, 0x00ff_00ff),
            (4, 0x0f0f_0f0f),
            (2, 0x3333_3333),
            (1, 0x5555_5555),
        ] {
            bits = (bits | bits << shift) & mask;
        }
        bits
    };
    spread(at.x) | spread(at.y) << 1
}

impl Features {
    pub fn new(mut laid: Vec<Feature>) -> Self {
        laid.sort_by_key(|feature| (feature.order, feature.owner));
        let reaches: Vec<(Vec3, Vec3)> = laid.iter().map(Feature::reach).collect();
        let mut places: Vec<u32> = (0..laid.len() as u32).collect();
        places.sort_by_cached_key(|at| {
            let (min, max) = reaches[*at as usize];
            along_curve(Vec2::new(min.x + max.x, min.z + max.z) * 0.5)
        });
        Self {
            laid: laid.into(),
            reaches: BoxRow::new(places.iter().map(|at| reaches[*at as usize])),
            places: places.into(),
        }
    }

    pub fn over(&self, min: Vec3, max: Vec3) -> Vec<&Feature> {
        let mut found = Vec::new();
        self.reaches
            .meeting(min, max, |at| found.push(self.places[at]));
        found.sort_unstable();
        found
            .into_iter()
            .map(|at| &self.laid[at as usize])
            .collect()
    }

    pub(super) fn differing(&self, other: &Self) -> Vec<(Vec3, Vec3)> {
        fn lacks<'a>(of: &'a Features) -> impl Fn(&&Feature) -> bool + 'a {
            let mut known: FxHashMap<u64, Vec<&Feature>> = FxHashMap::default();
            for feature in of.iter() {
                known.entry(feature.owner).or_default().push(feature);
            }
            move |feature| {
                known
                    .get(&feature.owner)
                    .is_none_or(|known| !known.contains(feature))
            }
        }
        self.iter()
            .filter(lacks(other))
            .chain(other.iter().filter(lacks(self)))
            .map(Feature::reach)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_query_preserves_feature_order() {
        let ball = |owner: u64, order: i32, x: f32| Feature {
            order,
            ..Feature::new(
                owner,
                FeatureKind::Solid {
                    shape: Shape::Ball {
                        center: Vec3::new(x, 0.0, 0.0),
                        radius: 2.0,
                    },
                    cut: false,
                    blend: 0.0,
                },
            )
        };
        let mut laid: Vec<Feature> = (0..90)
            .map(|at| ball(at, 0, at as f32 * 50.0 - 2000.0))
            .collect();
        laid.extend([ball(100, 3, 0.0), ball(101, -1, 4.0), ball(102, 2, 2.0)]);
        let features = Features::new(laid);
        let owners = |min: Vec3, max: Vec3| -> Vec<u64> {
            let found = features.over(min, max);
            found.iter().map(|feature| feature.owner).collect()
        };
        assert_eq!(owners(Vec3::ZERO, Vec3::ONE), [101, 40, 102, 100]);
        assert_eq!(owners(Vec3::Y * 7.0, Vec3::Y * 9.0), [0; 0]);
    }

    #[test]
    fn ribbon_query_excludes_distant_segments() {
        let points = (0..200).map(|at| RibbonPoint {
            position: Vec3::new(at as f32 * 4.0, 0.0, 0.0),
            half_width: 3.0,
            depth: 1.0,
        });
        let road = Ribbon::new(RibbonMode::Flatten, points.collect(), 2.0);
        let near = |x: f32, z: f32| {
            let point = Vec3::new(x, 0.0, z);
            let mut near = 0;
            road.stretches_in(point, point, |_| near += 1);
            near
        };
        assert_eq!(near(402.0, 0.0), 3);
        assert_eq!(near(402.0, 5.5), 0);
    }
}
