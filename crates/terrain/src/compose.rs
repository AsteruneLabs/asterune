mod bricks;
mod columns;
mod features;
mod material;
mod rugged;

pub(crate) use features::{Laid, stamped_range};
pub use material::{Ground, Materials, Mix};

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::Layer;
use glam::{IVec3, Vec3};

pub use columns::{Columns, HeightSampler};

pub(crate) fn rugged_reach(field: &TerrainField) -> f32 {
    field.palette().most_rugged() * rugged::MOST_ALONG
}

pub const QUARTER: f32 = 0.25;
pub const PER_METRE: i32 = 4;

const FAR: f32 = (1 << 26) as f32;

pub(crate) fn within_reach(point: Vec3) -> Vec3 {
    point.clamp(Vec3::splat(-FAR), Vec3::splat(FAR))
}

pub const AIR: f32 = 4.0;

#[derive(Clone, Debug)]
pub struct Samples {
    pub origin: IVec3,
    pub size: IVec3,
    pub stride: i32,
    pub distance: Vec<f32>,
}

impl Samples {
    pub fn between(&self, low: IVec3, t: Vec3) -> f32 {
        let mut sum = 0.0;
        for (y, wy) in [(0, 1.0 - t.y), (1, t.y)] {
            for (z, wz) in [(0, 1.0 - t.z), (1, t.z)] {
                for (x, wx) in [(0, 1.0 - t.x), (1, t.x)] {
                    let weight = wx * wy * wz;
                    if weight > 0.0 {
                        sum += self.get(low + IVec3::new(x, y, z)) * weight;
                    }
                }
            }
        }
        sum
    }

    pub fn index(&self, at: IVec3) -> usize {
        ((at.y * self.size.z + at.z) * self.size.x + at.x) as usize
    }

    pub fn get(&self, at: IVec3) -> f32 {
        self.distance[self.index(at)]
    }

    pub fn position(&self, at: IVec3) -> Vec3 {
        (self.origin + at * self.stride).as_vec3() * QUARTER
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        (self.position(IVec3::ZERO), self.position(self.size - 1))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Until {
    All,
    Before(Layer, usize),
}

impl Until {
    fn includes(self, layer: Layer, level: usize) -> bool {
        match self {
            Self::All => true,
            Self::Before(stop, at) => layer < stop || (layer == stop && level > at),
        }
    }
}

pub fn compose(field: &TerrainField, origin: IVec3, size: IVec3, stride: i32) -> Samples {
    compose_until(field, origin, size, stride, Until::All)
}

pub fn compose_until(
    field: &TerrainField,
    origin: IVec3,
    size: IVec3,
    stride: i32,
    until: Until,
) -> Samples {
    let columns = Columns::new(field, origin.x, origin.z, (size.x, size.z), stride);
    compose_over(field, &columns, origin.y, size.y, until)
}

pub(crate) fn compose_with_plain(
    field: &TerrainField,
    origin: IVec3,
    size: IVec3,
    stride: i32,
) -> (Samples, Option<Samples>) {
    let mut columns = Columns::new(field, origin.x, origin.z, (size.x, size.z), stride);
    let samples = compose_over(field, &columns, origin.y, size.y, Until::All);
    let rock = !std::mem::take(&mut columns.rugged).is_empty();
    let plain = rock.then(|| compose_over(field, &columns, origin.y, size.y, Until::All));
    (samples, plain)
}

pub fn compose_over(
    field: &TerrainField,
    columns: &Columns,
    bottom: i32,
    rows: i32,
    until: Until,
) -> Samples {
    let mut samples = landscape(columns, bottom, rows);
    bricks::lay(field, &mut samples, Layer::Under, until);
    if until == Until::All || matches!(until, Until::Before(Layer::Over, _)) {
        features::lay(field, &mut samples);
    }
    bricks::lay(field, &mut samples, Layer::Over, until);
    samples
}

fn landscape(columns: &Columns, bottom: i32, rows: i32) -> Samples {
    let size = IVec3::new(columns.size.0, rows, columns.size.1);
    let mut samples = Samples {
        origin: IVec3::new(columns.origin.0, bottom, columns.origin.1),
        size,
        stride: columns.stride,
        distance: vec![0.0; size.element_product() as usize],
    };
    let places = (0..rows).flat_map(|y| (0..size.z).map(move |z| (y, z)));
    let across = samples.distance.chunks_exact_mut(size.x.max(1) as usize);
    for ((y, z), out) in places.zip(across) {
        landscape_row(columns, bottom + y * columns.stride, z, out);
    }
    samples
}

pub(crate) fn landscape_row(columns: &Columns, y: i32, z: i32, out: &mut [f32]) {
    let first = (z * columns.size.0) as usize;
    let ground = columns.height[first..].iter().zip(&columns.slope[first..]);
    let y = y as f32 * QUARTER;
    for (out, (height, slope)) in out.iter_mut().zip(ground) {
        *out = if height.is_nan() {
            AIR
        } else {
            (y - height) * slope
        };
    }
    let Some(reaches) = columns.rugged.get(first..) else {
        return;
    };
    let noise = crate::noise::Noise::new(0x5caff);
    let along = (columns.origin.1 + z * columns.stride) as f32 * QUARTER;
    for (index, (out, reach)) in out.iter_mut().zip(reaches).enumerate() {
        if *reach > 0.0 {
            let across = columns.origin.0 + index as i32 * columns.stride;
            let point = Vec3::new(across as f32 * QUARTER, y, along);
            *out = rugged::shape(noise, point, *out, *reach);
        }
    }
}

pub fn distance_at(field: &TerrainField, point: Vec3) -> f32 {
    Probe::new(field).distance(point)
}

pub struct Probe<'f> {
    field: &'f TerrainField,
    columns: Option<Columns>,
}

impl<'f> Probe<'f> {
    pub fn new(field: &'f TerrainField) -> Self {
        Self {
            field,
            columns: None,
        }
    }

    pub fn distance(&mut self, point: Vec3) -> f32 {
        let at = within_reach(point) / QUARTER;
        let low = at.floor();
        let t = at - low;
        let corner = low.as_ivec3();
        let columns = match self.columns.take() {
            Some(columns) if columns.origin == (corner.x, corner.z) => columns,
            _ => Columns::new(self.field, corner.x, corner.z, (2, 2), 1),
        };
        let samples = compose_over(self.field, &columns, corner.y, 2, Until::All);
        self.columns = Some(columns);
        samples.between(IVec3::ZERO, t)
    }
}

#[cfg(test)]
pub(crate) mod tests;
