use std::cell::OnceCell;
use std::sync::Arc;

use asterune_core_types::terrain::features::{FeatureKind, RibbonMode};
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{
    BRICK_BANDS, BRICK_CELLS, BRICK_SIDE, Brick, KEEP_MATERIAL, Layer, STEPS_PER_METRE,
};
use glam::{IVec3, Vec3};

use super::{Here, Reshape, Touch, told};
use crate::compose::{Columns, PER_METRE, Samples, Until, compose, compose_until, landscape_row};
use crate::wide::wide;

pub(super) struct Written {
    pub(super) at: IVec3,
    pub(super) brick: Arc<Brick>,
    pub(super) low: Vec3,
    pub(super) high: Vec3,
}

pub(super) struct Stacks<'a, 'e, D, M> {
    pub(super) before: &'a TerrainField,
    pub(super) under: &'a TerrainField,
    pub(super) others: &'a [(Vec3, Vec3)],
    pub(super) edit: &'a Reshape<'e, D, M>,
    pub(super) min: Vec3,
    pub(super) max: Vec3,
    pub(super) layer: Layer,
    pub(super) level: usize,
}

#[derive(Clone, Copy)]
struct Part {
    at: IVec3,
    from: IVec3,
    to: IVec3,
}

impl Part {
    fn corner(&self) -> IVec3 {
        self.at * BRICK_SIDE + self.from
    }

    fn size(&self) -> IVec3 {
        self.to - self.from + 1
    }

    fn is_whole(&self) -> bool {
        self.size() == IVec3::splat(BRICK_SIDE)
    }
}

const ROW: usize = BRICK_SIDE as usize;

enum Ground<'a> {
    On(&'a Columns),
    Clear(f32),
    Shaped {
        samples: Samples,
        pad: i32,
        under: OnceCell<Samples>,
    },
}

struct Row<'a> {
    start: Vec3,
    now: [f32; ROW],
    solid: [f32; ROW],
    kept: ([i16; ROW], [u8; ROW]),
    around: Option<(&'a Samples, IVec3)>,
}

struct Clear {
    air_from: f32,
    solid_to: f32,
}

impl Clear {
    fn of(columns: &Columns, band: f32) -> Self {
        let mut clear = Self {
            air_from: f32::NEG_INFINITY,
            solid_to: f32::INFINITY,
        };
        for (index, height) in columns.height.iter().enumerate() {
            if height.is_nan() {
                clear.solid_to = f32::NEG_INFINITY;
                continue;
            }
            let away = columns.settled_from(index).max(band) / columns.slope[index] + 0.01;
            clear.air_from = clear.air_from.max(height + away);
            clear.solid_to = clear.solid_to.min(height - away);
        }
        clear
    }
}

impl<D, M> Stacks<'_, '_, D, M>
where
    D: Fn(&Here) -> f32 + Copy,
    M: Fn(&Here, f32) -> u8 + Copy,
{
    fn cell(&self) -> f32 {
        BRICK_CELLS[self.level]
    }

    fn stride(&self) -> i32 {
        (self.cell() * PER_METRE as f32) as i32
    }

    fn part(&self, at: IVec3) -> Option<Part> {
        let (cell, corner) = (self.cell(), at * BRICK_SIDE);
        let part = Part {
            at,
            from: ((self.min / cell).ceil().as_ivec3() - corner).max(IVec3::ZERO),
            to: ((self.max / cell).floor().as_ivec3() - corner).min(IVec3::splat(BRICK_SIDE - 1)),
        };
        if part.from.cmpgt(part.to).any() {
            return None;
        }
        let (middle, radius) = self.ball(&part);
        ((self.edit.touches)(middle, radius) != Touch::Nothing).then_some(part)
    }

    fn ball(&self, part: &Part) -> (Vec3, f32) {
        let half = (part.size() - 1).as_vec3() * self.cell() * 0.5;
        (part.corner().as_vec3() * self.cell() + half, half.length())
    }

    fn others(&self, parts: &[Part]) -> Vec<(f32, f32)> {
        let (first, last) = (&parts[0], &parts[parts.len() - 1]);
        let low = first.corner().as_vec3() * self.cell();
        let high = (last.corner() + last.size() - 1).as_vec3() * self.cell();
        let bricks = self.others.iter().filter(|(from, to)| {
            from.x <= high.x && to.x >= low.x && from.z <= high.z && to.z >= low.z
        });
        let features = self.before.features().over(low, high);
        let features = features.into_iter().filter(|feature| match &feature.kind {
            FeatureKind::Stamp(_) => false,
            FeatureKind::Ribbon(ribbon) => ribbon.mode != RibbonMode::Paint,
            FeatureKind::Solid { .. } => true,
        });
        bricks
            .copied()
            .chain(features.map(|feature| feature.reach()))
            .map(|(low, high)| (low.y, high.y))
            .collect()
    }

    pub(super) fn shape(&self, at: &[IVec3]) -> Vec<Written> {
        let parts: Vec<Part> = at.iter().filter_map(|at| self.part(*at)).collect();
        let Some(first) = parts.first() else {
            return Vec::new();
        };
        let others = self.others(&parts);
        let columns = OnceCell::new();
        let stand = || {
            columns.get_or_init(|| {
                let (corner, size) = (first.corner() * self.stride(), first.size());
                let size = (size.x, size.z);
                let columns = Columns::new(self.before, corner.x, corner.z, size, self.stride());
                let clear = Clear::of(&columns, BRICK_BANDS[self.level]);
                (columns, clear)
            })
        };
        let shape = |part: &Part| {
            let bottom = part.corner().y as f32 * self.cell();
            let top = bottom + (part.size().y - 1) as f32 * self.cell();
            let alone = !others
                .iter()
                .any(|(low, high)| *low <= top && *high >= bottom);
            let old = self.before.brick(self.layer, self.level, part.at);
            if !alone || self.edit.margin > 0.0 {
                return self.shape_brick(part, old, &self.shaped(part));
            }
            let (columns, clear) = stand();
            let band = BRICK_BANDS[self.level];
            let base = if bottom >= clear.air_from {
                Some(band)
            } else if top <= clear.solid_to {
                Some(-band)
            } else {
                None
            };
            let even = base.and_then(|base| {
                let kept = old.map_or(Some((0, KEEP_MATERIAL)), |old| old.uniform())?;
                Some((base, kept))
            });
            if let Some((base, (offset, laid))) = even {
                let now = base + f32::from(offset) / STEPS_PER_METRE;
                if self.edit.idle.leaves(now, laid, band) {
                    return None;
                }
                let (middle, radius) = self.ball(part);
                if part.is_whole() && (self.edit.touches)(middle, radius) == Touch::Same {
                    return self.shape_even(part, base, (offset, laid));
                }
            }
            let ground = match base {
                Some(base) if self.edit.solid.is_some() => Ground::Clear(base),
                _ => Ground::On(columns),
            };
            self.shape_brick(part, old, &ground)
        };
        parts.iter().filter_map(shape).collect()
    }

    fn shaped(&self, part: &Part) -> Ground<'static> {
        let pad = (self.edit.margin / self.cell()).ceil() as i32;
        let (corner, size) = (part.corner() - pad, part.size() + 2 * pad);
        Ground::Shaped {
            samples: compose(self.before, corner * self.stride(), size, self.stride()),
            pad,
            under: OnceCell::new(),
        }
    }

    fn shape_even(&self, part: &Part, base: f32, known: (i16, u8)) -> Option<Written> {
        let band = BRICK_BANDS[self.level];
        let now = base + f32::from(known.0) / STEPS_PER_METRE;
        let here = Here {
            point: (part.corner() + BRICK_SIDE / 2).as_vec3() * self.cell(),
            distance: now,
            laid: known.1,
            solid: f32::NEG_INFINITY,
            cell: self.cell(),
            around: None,
            at: IVec3::ZERO,
        };
        let mut offset = known.0;
        let after = (self.edit.distance)(&here);
        if told(after, band) != told(now, band) {
            offset = rounded((told(after, band) - base) * STEPS_PER_METRE);
        }
        let laid = (self.edit.material)(&here, after);
        ((offset, laid) != known).then(|| {
            let brick = Brick::even(offset, laid);
            self.written(part, brick, IVec3::ZERO, part.size() - 1)
        })
    }

    fn shape_brick(
        &self,
        part: &Part,
        old: Option<&Arc<Brick>>,
        ground: &Ground<'_>,
    ) -> Option<Written> {
        let mut written = None;
        wide(
            #[inline(always)]
            || written = self.shape_rows(part, old, ground),
        );
        written
    }

    #[inline(always)]
    fn shape_rows(
        &self,
        part: &Part,
        old: Option<&Arc<Brick>>,
        ground: &Ground<'_>,
    ) -> Option<Written> {
        let (cell, stride, band) = (self.cell(), self.stride(), BRICK_BANDS[self.level]);
        let (corner, size) = (part.corner(), part.size());
        let wide_by = size.x as usize;
        let half = (size.x - 1) as f32 * cell * 0.5;
        let mut shaped: Option<Brick> = None;
        let mut touched: Option<(IVec3, IVec3)> = None;
        for at in (0..size.y).flat_map(|y| (0..size.z).map(move |z| IVec3::new(0, y, z))) {
            let start = (corner + at).as_vec3() * cell;
            let middle = start + Vec3::X * half;
            let mut solid = [f32::NEG_INFINITY; ROW];
            if let Some(told) = self.edit.solid {
                told(start, cell, &mut solid[..wide_by]);
                if solid[..wide_by]
                    .iter()
                    .fold(true, |all, at| all & (*at >= band))
                {
                    continue;
                }
            } else if (self.edit.touches)(middle, half) == Touch::Nothing {
                continue;
            }
            let first = Brick::index(part.from + at);
            let kept = old.map_or(([0; ROW], [KEEP_MATERIAL; ROW]), |old| {
                let (offset, laid) = (&old.offset[first..], &old.material[first..]);
                (whole(&offset[..wide_by]), whole(&laid[..wide_by]))
            });
            let mut under = [0.0; ROW];
            let mut now = [0.0; ROW];
            let mut around = None;
            match ground {
                Ground::Clear(base) => under = [*base; ROW],
                Ground::On(columns) => {
                    let y = (corner.y + at.y) * stride;
                    landscape_row(columns, y, at.z, &mut under[..wide_by]);
                }
                Ground::Shaped { samples, pad, .. } => {
                    now = whole(&samples.distance[samples.index(at + *pad)..][..wide_by]);
                    around = Some((samples, at + *pad));
                }
            }
            if around.is_none() {
                now = under;
                if old.is_some() {
                    for index in 0..ROW {
                        let offset = f32::from(kept.0[index]) / STEPS_PER_METRE;
                        now[index] = told(under[index], band) + offset;
                    }
                }
            }
            if self
                .edit
                .idle
                .leaves_all(&now[..wide_by], &kept.1[..wide_by], band)
            {
                continue;
            }
            let row = Row {
                start,
                now,
                solid,
                kept,
                around,
            };
            let under = || match ground {
                Ground::Shaped { under, .. } => {
                    let under = under.get_or_init(|| {
                        let until = Until::Before(self.layer, self.level);
                        compose_until(self.under, corner * stride, size, stride, until)
                    });
                    whole(&under.distance[under.index(at)..][..wide_by])
                }
                _ => under,
            };
            let (offset, laid) = if wide_by == ROW {
                self.shape_row(&row, ROW, under)
            } else {
                self.shape_row(&row, wide_by, under)
            };
            let mut changed = 0u32;
            for index in 0..ROW {
                let differs = (offset[index] != kept.0[index]) | (laid[index] != kept.1[index]);
                changed |= u32::from(differs) << index;
            }
            changed &= (1 << wide_by) - 1;
            if changed == 0 {
                continue;
            }
            let (low, high) = (changed.trailing_zeros(), changed.ilog2());
            let brick = shaped
                .get_or_insert_with(|| old.map_or_else(Brick::empty, |brick| (**brick).clone()));
            brick.offset[first..][..wide_by].copy_from_slice(&offset[..wide_by]);
            brick.material[first..][..wide_by].copy_from_slice(&laid[..wide_by]);
            let (low, high) = (at.with_x(low as i32), at.with_x(high as i32));
            touched = Some(touched.map_or((low, high), |(least, most)| {
                (least.min(low), most.max(high))
            }));
        }
        let (low, high) = touched?;
        Some(self.written(part, shaped?.shared(), low, high))
    }

    #[inline(always)]
    fn shape_row(
        &self,
        row: &Row<'_>,
        count: usize,
        under: impl FnOnce() -> [f32; ROW],
    ) -> ([i16; ROW], [u8; ROW]) {
        let (band, cell) = (BRICK_BANDS[self.level], self.cell());
        let here = |index: usize, distance: f32, solid: f32, laid: u8| Here {
            point: row.start.with_x(row.start.x + index as f32 * cell),
            distance,
            laid,
            solid,
            cell,
            around: row.around.map(|(samples, _)| samples),
            at: row
                .around
                .map_or(IVec3::ZERO, |(_, at)| at + IVec3::X * index as i32),
        };
        let (now, (mut offset, mut material)) = (row.now, row.kept);
        let (distance, lay, solid) = (self.edit.distance, self.edit.material, row.solid);
        let (mut after, laid) = ([0.0; ROW], material);
        for index in 0..count {
            let here = here(index, now[index], solid[index], laid[index]);
            after[index] = distance(&here);
            material[index] = lay(&here, after[index]);
        }
        let mut moves = false;
        for index in 0..count {
            moves |= told(after[index], band) != told(now[index], band);
        }
        if moves {
            let under = under();
            for index in 0..count {
                let goal = told(after[index], band);
                let by = rounded((goal - told(under[index], band)) * STEPS_PER_METRE);
                let same = goal == told(now[index], band);
                offset[index] = if same { offset[index] } else { by };
            }
        }
        (offset, material)
    }

    fn written(&self, part: &Part, brick: Arc<Brick>, low: IVec3, high: IVec3) -> Written {
        let place = |local: IVec3| (part.corner() + local).as_vec3() * self.cell();
        Written {
            at: part.at,
            brick,
            low: place(low) - self.cell(),
            high: place(high) + self.cell(),
        }
    }
}

#[inline(always)]
fn whole<T: Copy + Default>(part: &[T]) -> [T; ROW] {
    <[T; ROW]>::try_from(part).unwrap_or_else(|_| {
        let mut row = [T::default(); ROW];
        row[..part.len()].copy_from_slice(part);
        row
    })
}

#[inline(always)]
fn rounded(steps: f32) -> i16 {
    let whole = steps as i32;
    let rest = steps - whole as f32;
    (whole + i32::from(rest >= 0.5) - i32::from(rest <= -0.5)) as i16
}
