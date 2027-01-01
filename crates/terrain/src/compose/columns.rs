use asterune_core_types::terrain::features::FeatureKind;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{HeightTile, OffsetTile, TILE_SIDE};
use glam::{IVec2, Vec2, Vec3};
use std::sync::Arc;

use super::features::{Laid, stamped};
use super::{PER_METRE, QUARTER};

#[derive(Clone, Debug)]
pub struct Columns {
    pub origin: (i32, i32),
    pub size: (i32, i32),
    pub stride: i32,
    pub height: Vec<f32>,
    pub slope: Vec<f32>,
    pub(super) rugged: Vec<f32>,
}

impl Columns {
    pub fn new(field: &TerrainField, x: i32, z: i32, size: (i32, i32), stride: i32) -> Self {
        let count = (size.0 * size.1) as usize;
        let mut columns = Self {
            origin: (x, z),
            size,
            stride,
            height: vec![f32::NAN; count],
            slope: vec![1.0; count],
            rugged: Vec::new(),
        };
        if !field.has_heights() {
            return columns;
        }
        let mut sampler = HeightSampler::new(field);
        if stride <= PER_METRE && PER_METRE % stride == 0 {
            let pad = PER_METRE / stride;
            let wide = (size.0 + 2 * pad, size.1 + 2 * pad);
            let heights = block(&mut sampler, x - PER_METRE, z - PER_METRE, wide, stride);
            for row in 0..size.1 {
                for column in 0..size.0 {
                    let at = |dx: i32, dz: i32| {
                        heights[((row + pad + dz) * wide.0 + column + pad + dx) as usize]
                    };
                    let index = (row * size.0 + column) as usize;
                    let height = at(0, 0);
                    columns.height[index] = height;
                    columns.slope[index] =
                        flatness(height, at(-pad, 0), at(pad, 0), at(0, -pad), at(0, pad));
                }
            }
        } else {
            for row in 0..size.1 {
                for column in 0..size.0 {
                    let (px, pz) = (x + column * stride, z + row * stride);
                    let index = (row * size.0 + column) as usize;
                    let height = sampler.height(px, pz);
                    columns.height[index] = height;
                    if height.is_nan() {
                        continue;
                    }
                    columns.slope[index] = flatness(
                        height,
                        sampler.height(px - PER_METRE, pz),
                        sampler.height(px + PER_METRE, pz),
                        sampler.height(px, pz - PER_METRE),
                        sampler.height(px, pz + PER_METRE),
                    );
                }
            }
        }
        columns.rugged = super::rugged::reaches(field, &columns);
        columns
    }

    pub(crate) fn settled_from(&self, index: usize) -> f32 {
        self.rugged
            .get(index)
            .map_or(0.0, |reach| reach * super::rugged::FELT)
    }

    pub fn range(&self) -> Option<(f32, f32)> {
        self.height.iter().filter(|height| !height.is_nan()).fold(
            None,
            |range: Option<(f32, f32)>, height| {
                Some(range.map_or((*height, *height), |(low, high)| {
                    (low.min(*height), high.max(*height))
                }))
            },
        )
    }
}

fn flatness(height: f32, west: f32, east: f32, north: f32, south: f32) -> f32 {
    let rise = |low: f32, high: f32| match (low.is_nan(), high.is_nan()) {
        (false, false) => (high - low) * 0.5,
        (true, false) => high - height,
        (false, true) => height - low,
        (true, true) => 0.0,
    };
    let (x, z) = (rise(west, east), rise(north, south));
    1.0 / (1.0 + x * x + z * z).sqrt()
}

fn weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    ]
}

fn between(samples: [f32; 4], t: f32) -> f32 {
    let [mut a, b, c, mut d] = samples;
    if t == 0.0 {
        return b;
    }
    if b.is_nan() || c.is_nan() {
        return f32::NAN;
    }
    if a.is_nan() {
        a = b;
    }
    if d.is_nan() {
        d = c;
    }
    let [wa, wb, wc, wd] = weights(t);
    a * wa + b * wb + c * wc + d * wd
}

pub struct HeightSampler<'f> {
    field: &'f TerrainField,
    stamped: bool,
    heights: [HeightSlot<'f>; SLOTS],
    offsets: [Option<((i32, i32), Option<&'f Arc<OffsetTile>>)>; SLOTS],
    raised: Known,
    lattice: Known,
}

#[derive(Default)]
struct Known(Vec<(i32, i32, f32)>);

impl Known {
    const SIDE: i32 = 64;

    fn many() -> Self {
        let nowhere = (i32::MAX, i32::MAX, 0.0);
        Self(vec![nowhere; (Self::SIDE * Self::SIDE) as usize])
    }

    fn get(&mut self, x: i32, z: i32, make: impl FnOnce() -> f32) -> f32 {
        let slot = (z & (Self::SIDE - 1)) * Self::SIDE + (x & (Self::SIDE - 1));
        let Some(slot) = self.0.get_mut(slot as usize) else {
            return make();
        };
        if (slot.0, slot.1) != (x, z) {
            *slot = (x, z, make());
        }
        slot.2
    }
}

const SLOTS: usize = 4;

fn slot_of(x: i32, z: i32) -> usize {
    (x & 1 | (z & 1) << 1) as usize
}

#[derive(Default)]
struct HeightSlot<'f> {
    at: Option<(i32, i32)>,
    tile: Option<&'f Arc<HeightTile>>,
    stamps: Vec<Laid<'f>>,
}

fn split(at: i32) -> (i32, i32) {
    (at.div_euclid(TILE_SIDE), at.rem_euclid(TILE_SIDE))
}

impl<'f> HeightSampler<'f> {
    pub fn new(field: &'f TerrainField) -> Self {
        Self {
            stamped: !field.features().is_empty(),
            ..Self::stored(field)
        }
    }

    pub fn stored(field: &'f TerrainField) -> Self {
        Self {
            field,
            stamped: false,
            heights: Default::default(),
            offsets: Default::default(),
            raised: Known::default(),
            lattice: Known::default(),
        }
    }

    pub fn remembering(self) -> Self {
        Self {
            raised: Known::many(),
            lattice: Known::many(),
            ..self
        }
    }

    fn height_slot(&mut self, x: i32, z: i32) -> &HeightSlot<'f> {
        let slot = &mut self.heights[slot_of(x, z)];
        if slot.at != Some((x, z)) {
            slot.at = Some((x, z));
            slot.tile = self.field.height_tile(x, z);
            slot.stamps.clear();
            if self.stamped && slot.tile.is_some() {
                let low = IVec2::new(x, z).as_vec2() * TILE_SIDE as f32;
                let high = low + (TILE_SIDE - 1) as f32;
                let features = self.field.features().over(
                    Vec3::new(low.x, f32::NEG_INFINITY, low.y),
                    Vec3::new(high.x, f32::INFINITY, high.y),
                );
                slot.stamps.extend(features.into_iter().filter_map(
                    |feature| match &feature.kind {
                        FeatureKind::Stamp(stamp) => Some(Laid::new(stamp)),
                        _ => None,
                    },
                ));
            }
        }
        slot
    }

    pub fn height_tile(&mut self, x: i32, z: i32) -> Option<&'f Arc<HeightTile>> {
        self.height_slot(x, z).tile
    }

    pub fn offset_tile(&mut self, x: i32, z: i32) -> Option<&'f Arc<OffsetTile>> {
        match &mut self.offsets[slot_of(x, z)] {
            Some((at, tile)) if *at == (x, z) => *tile,
            slot => {
                let tile = self.field.offset_tile(x, z);
                *slot = Some(((x, z), tile));
                tile
            }
        }
    }

    fn raw(&mut self, x: i32, z: i32) -> f32 {
        let ((tx, lx), (tz, lz)) = (split(x), split(z));
        let slot = self.height_slot(tx, tz);
        let height = slot
            .tile
            .map_or(f32::NAN, |tile| tile.height[(lz * TILE_SIDE + lx) as usize]);
        if slot.stamps.is_empty() || height.is_nan() {
            return height;
        }
        let stamps = &self.heights[slot_of(tx, tz)].stamps;
        self.raised.get(x, z, || {
            let column = Vec2::new(x as f32, z as f32);
            stamps
                .iter()
                .fold(height, |height, stamp| stamped(stamp, column, height))
        })
    }

    fn raw_offset(&mut self, x: i32, z: i32) -> f32 {
        let ((tx, lx), (tz, lz)) = (split(x), split(z));
        self.offset_tile(tx, tz)
            .map_or(0.0, |tile| tile.offset[(lz * TILE_SIDE + lx) as usize])
    }

    pub fn height(&mut self, x: i32, z: i32) -> f32 {
        let base = spline(x, z, PER_METRE, |x, z| self.raw(x, z));
        if base.is_nan() {
            return base;
        }
        base + spline(x, z, PER_METRE / 2, |x, z| self.raw_offset(x, z))
    }

    pub fn height_at(&mut self, x: f32, z: f32) -> f32 {
        let (x, z) = (x / QUARTER, z / QUARTER);
        let (lx, lz) = (x.floor(), z.floor());
        let (tx, tz) = (x - lx, z - lz);
        let (lx, lz) = (lx as i32, lz as i32);
        let mut sum = 0.0;
        let mut known = std::mem::take(&mut self.lattice);
        for (dz, wz) in [(0, 1.0 - tz), (1, tz)] {
            for (dx, wx) in [(0, 1.0 - tx), (1, tx)] {
                if wx * wz > 0.0 {
                    let (x, z) = (lx + dx, lz + dz);
                    sum += known.get(x, z, || self.height(x, z)) * wx * wz;
                }
            }
        }
        self.lattice = known;
        sum
    }
}

fn spline(x: i32, z: i32, cell: i32, mut raw: impl FnMut(i32, i32) -> f32) -> f32 {
    let (cx, fx) = (x.div_euclid(cell), x.rem_euclid(cell));
    let (cz, fz) = (z.div_euclid(cell), z.rem_euclid(cell));
    if fx == 0 && fz == 0 {
        return raw(cx, cz);
    }
    let (tx, tz) = (fx as f32 / cell as f32, fz as f32 / cell as f32);
    let mut row = |dz: i32| {
        let z = cz + dz;
        if fx == 0 {
            return raw(cx, z);
        }
        between(
            [raw(cx - 1, z), raw(cx, z), raw(cx + 1, z), raw(cx + 2, z)],
            tx,
        )
    };
    if fz == 0 {
        return row(0);
    }
    between([row(-1), row(0), row(1), row(2)], tz)
}

fn block(
    sampler: &mut HeightSampler<'_>,
    x: i32,
    z: i32,
    size: (i32, i32),
    stride: i32,
) -> Vec<f32> {
    let mut out = vec![0.0; (size.0 * size.1) as usize];
    upsample(x, z, size, stride, PER_METRE, &mut out, |x, z| {
        sampler.raw(x, z)
    });
    let reach = |start: i32, count: i32| {
        split((start.div_euclid(2)) - 1).0..=split((start + count * stride).div_euclid(2) + 2).0
    };
    let sculpted =
        reach(z, size.1).any(|tz| reach(x, size.0).any(|tx| sampler.offset_tile(tx, tz).is_some()));
    if sculpted {
        upsample(x, z, size, stride, PER_METRE / 2, &mut out, |x, z| {
            sampler.raw_offset(x, z)
        });
    }
    out
}

fn upsample(
    x: i32,
    z: i32,
    size: (i32, i32),
    stride: i32,
    cell: i32,
    out: &mut [f32],
    mut raw: impl FnMut(i32, i32) -> f32,
) {
    let first = z.div_euclid(cell) - 1;
    let last = (z + (size.1 - 1) * stride).div_euclid(cell) + 2;
    let left = x.div_euclid(cell) - 1;
    let right = (x + (size.0 - 1) * stride).div_euclid(cell) + 2;
    let width = size.0 as usize;
    let mut line = vec![0.0; (right - left + 1) as usize];
    let mut rows = vec![0.0; (last - first + 1) as usize * width];
    for source in first..=last {
        for (slot, x) in line.iter_mut().zip(left..=right) {
            *slot = raw(x, source);
        }
        let row = &mut rows[(source - first) as usize * width..][..width];
        for (column, slot) in row.iter_mut().enumerate() {
            let at = x + column as i32 * stride;
            let start = (at.div_euclid(cell) - 1 - left) as usize;
            let t = at.rem_euclid(cell) as f32 / cell as f32;
            *slot = between(
                [
                    line[start],
                    line[start + 1],
                    line[start + 2],
                    line[start + 3],
                ],
                t,
            );
        }
    }
    for (row, line) in out.chunks_exact_mut(width).enumerate() {
        let at = z + row as i32 * stride;
        let start = (at.div_euclid(cell) - 1 - first) as usize;
        let t = at.rem_euclid(cell) as f32 / cell as f32;
        for (column, slot) in line.iter_mut().enumerate() {
            let sample = |row: usize| rows[(start + row) * width + column];
            *slot += between([sample(0), sample(1), sample(2), sample(3)], t);
        }
    }
}
