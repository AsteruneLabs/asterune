use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

use glam::{IVec2, IVec3, Vec3};

use super::TerrainDecodeError;
use super::encoding::{push_varint, read_varint};
use super::palette::Palette;
use super::plane::Plane;

pub const STEPS_PER_METRE: f32 = 256.0;

pub const HEIGHT_CELL: f32 = 1.0;
pub const OFFSET_CELL: f32 = 0.5;
pub const TILE_SIDE: i32 = 64;
pub const TILE_SAMPLES: usize = (TILE_SIDE * TILE_SIDE) as usize;

pub const BRICK_SIDE: i32 = 16;
pub const BRICK_SAMPLES: usize = (BRICK_SIDE * BRICK_SIDE * BRICK_SIDE) as usize;
pub const BRICK_LEVELS: usize = 3;
pub const BRICK_CELLS: [f32; BRICK_LEVELS] = [0.25, 0.5, 1.0];
pub const BRICK_BANDS: [f32; BRICK_LEVELS] = [1.0, 2.0, 4.0];

pub const KEEP_MATERIAL: u8 = u8::MAX;

pub fn quantize(value: f32) -> f32 {
    (value * STEPS_PER_METRE).round() / STEPS_PER_METRE
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Layer {
    Under,
    Over,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TileKey {
    Height {
        z: i32,
        x: i32,
    },
    Offset {
        z: i32,
        x: i32,
    },
    Brick {
        layer: Layer,
        level: u8,
        y: i32,
        z: i32,
        x: i32,
    },
    Palette,
}

const PALETTE_KIND: u8 = 255;

pub const NOWHERE: (Vec3, Vec3) = (Vec3::INFINITY, Vec3::NEG_INFINITY);

const REACH: u32 = 1 << 20;

impl TileKey {
    pub fn is_in_reach(&self) -> bool {
        self.header()
            .1
            .iter()
            .all(|value| value.unsigned_abs() <= REACH)
    }

    pub fn brick(layer: Layer, level: usize, at: IVec3) -> Self {
        Self::Brick {
            layer,
            level: level as u8,
            y: at.y,
            z: at.z,
            x: at.x,
        }
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let column = |x: i32, z: i32, cell: f32| {
            let side = TILE_SIDE as f32 * cell;
            let (x, z) = (x as f32 * side, z as f32 * side);
            (
                Vec3::new(x - cell, f32::NEG_INFINITY, z - cell),
                Vec3::new(x + side, f32::INFINITY, z + side),
            )
        };
        match *self {
            Self::Height { z, x } => column(x, z, HEIGHT_CELL),
            Self::Offset { z, x } => column(x, z, OFFSET_CELL),
            Self::Brick { level, y, z, x, .. } => {
                let cell = BRICK_CELLS[level as usize];
                let side = BRICK_SIDE as f32 * cell;
                let min = IVec3::new(x, y, z).as_vec3() * side;
                (min - Vec3::splat(cell), min + Vec3::splat(side))
            }
            Self::Palette => NOWHERE,
        }
    }

    fn header(&self) -> (u8, [i32; 3]) {
        match *self {
            Self::Height { z, x } => (0, [x, 0, z]),
            Self::Offset { z, x } => (1, [x, 0, z]),
            Self::Brick {
                layer,
                level,
                y,
                z,
                x,
            } => (
                2 + level + if layer == Layer::Over { 8 } else { 0 },
                [x, y, z],
            ),
            Self::Palette => (PALETTE_KIND, [0; 3]),
        }
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        let (kind, at) = self.header();
        out.push(kind);
        for axis in at {
            out.extend_from_slice(&axis.to_le_bytes());
        }
    }

    pub fn read(bytes: &[u8], offset: &mut usize) -> Result<Self, TerrainDecodeError> {
        let raw = bytes
            .get(*offset..*offset + 13)
            .ok_or(TerrainDecodeError::Truncated)?;
        *offset += 13;
        let axis = |at: usize| i32::from_le_bytes(raw[at..at + 4].try_into().expect("4 bytes"));
        let (x, y, z) = (axis(1), axis(5), axis(9));
        if [x, y, z].iter().any(|value| value.unsigned_abs() > REACH) {
            return Err(TerrainDecodeError::BadTile);
        }
        match raw[0] {
            0 => Ok(Self::Height { z, x }),
            1 => Ok(Self::Offset { z, x }),
            PALETTE_KIND => Ok(Self::Palette),
            kind => {
                let (over, level) = if kind >= 10 {
                    (true, kind - 10)
                } else {
                    (false, kind - 2)
                };
                if level as usize >= BRICK_LEVELS {
                    return Err(TerrainDecodeError::BadTile);
                }
                Ok(Self::Brick {
                    layer: if over { Layer::Over } else { Layer::Under },
                    level,
                    y,
                    z,
                    x,
                })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GroundTraits {
    pub flow: u8,
    pub sediment: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightSample {
    pub height: f32,
    pub surface: u8,
    pub under: u8,
    pub traits: GroundTraits,
}

impl HeightSample {
    pub const NONE: Self = Self {
        height: f32::NAN,
        surface: 0,
        under: 0,
        traits: GroundTraits {
            flow: 0,
            sediment: 0,
        },
    };

    pub fn is_ground(&self) -> bool {
        !self.height.is_nan()
    }

    fn same(&self, other: &Self) -> bool {
        (self.height == other.height || (self.height.is_nan() && other.height.is_nan()))
            && self.surface == other.surface
            && self.under == other.under
            && self.traits == other.traits
    }
}

pub const RANGE_SIDE: i32 = 8;
const RANGES: usize = ((TILE_SIDE / RANGE_SIDE) * (TILE_SIDE / RANGE_SIDE)) as usize;

type Ranges = Box<[Option<(f32, f32)>; RANGES + 1]>;

fn square_index(square: IVec2) -> usize {
    (square.y * (TILE_SIDE / RANGE_SIDE) + square.x) as usize
}

fn ranges_of(values: &[f32; TILE_SAMPLES]) -> (Ranges, u64) {
    let mut out: Ranges = Box::new([None; RANGES + 1]);
    let mut gaps = 0;
    let mut all = (f32::INFINITY, f32::NEG_INFINITY);
    let range = |(low, high): (f32, f32)| (low <= high).then_some((low, high));
    for z in 0..TILE_SIDE / RANGE_SIDE {
        for x in 0..TILE_SIDE / RANGE_SIDE {
            let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut gap = false;
            for row in 0..RANGE_SIDE {
                let start = ((z * RANGE_SIDE + row) * TILE_SIDE + x * RANGE_SIDE) as usize;
                for value in &values[start..start + RANGE_SIDE as usize] {
                    low = if *value < low { *value } else { low };
                    high = if *value > high { *value } else { high };
                    gap |= value.is_nan();
                }
            }
            let square = square_index(IVec2::new(x, z));
            out[square] = range((low, high));
            gaps |= u64::from(gap) << square;
            all = (all.0.min(low), all.1.max(high));
        }
    }
    out[RANGES] = range(all);
    (out, gaps)
}

#[derive(Clone)]
pub struct HeightTile {
    pub height: Box<[f32; TILE_SAMPLES]>,
    pub surface: Plane<u8>,
    pub under: Plane<u8>,
    pub traits: Plane<GroundTraits>,
    ranges: Ranges,
    gaps: u64,
}

impl HeightTile {
    pub fn empty() -> Self {
        Self {
            height: Box::new([f32::NAN; TILE_SAMPLES]),
            surface: Plane::One(0),
            under: Plane::One(0),
            traits: Plane::One(GroundTraits::default()),
            ranges: Box::new([None; RANGES + 1]),
            gaps: u64::MAX,
        }
    }

    pub fn get(&self, index: usize) -> HeightSample {
        HeightSample {
            height: self.height[index],
            surface: self.surface[index],
            under: self.under[index],
            traits: self.traits[index],
        }
    }

    pub fn set(&mut self, index: usize, sample: HeightSample) -> bool {
        let sample = if sample.height.is_finite() {
            HeightSample {
                height: quantize(sample.height.clamp(-HEIGHT_LIMIT, HEIGHT_LIMIT)),
                ..sample
            }
        } else {
            HeightSample::NONE
        };
        if self.get(index).same(&sample) {
            return false;
        }
        self.height[index] = sample.height;
        self.surface.put(index, sample.surface);
        self.under.put(index, sample.under);
        self.traits.put(index, sample.traits);
        true
    }

    pub fn range(&self, square: IVec2) -> Option<(f32, f32)> {
        self.ranges[square_index(square)]
    }

    pub fn whole_range(&self) -> Option<(f32, f32)> {
        self.ranges[RANGES]
    }

    pub fn settle(&mut self) {
        self.surface.settle();
        self.under.settle();
        self.traits.settle();
        (self.ranges, self.gaps) = ranges_of(&self.height);
    }

    pub fn has_gap(&self, square: IVec2) -> bool {
        self.gaps & 1 << square_index(square) != 0
    }

    pub fn has_gaps(&self) -> bool {
        self.gaps != 0
    }

    pub fn is_empty(&self) -> bool {
        self.whole_range().is_none()
    }

    pub(super) fn bytes(&self) -> usize {
        size_of_val(&*self.height) + self.surface.bytes() + self.under.bytes() + self.traits.bytes()
    }
}

pub const HEIGHT_LIMIT: f32 = 8192.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetSample {
    pub offset: f32,
    pub paint: u8,
}

impl OffsetSample {
    pub const NONE: Self = Self {
        offset: 0.0,
        paint: KEEP_MATERIAL,
    };
}

#[derive(Clone)]
pub struct OffsetTile {
    pub offset: Box<[f32; TILE_SAMPLES]>,
    pub paint: Plane<u8>,
    ranges: Ranges,
}

impl OffsetTile {
    pub fn empty() -> Self {
        Self {
            offset: Box::new([0.0; TILE_SAMPLES]),
            paint: Plane::One(KEEP_MATERIAL),
            ranges: Box::new([Some((0.0, 0.0)); RANGES + 1]),
        }
    }

    pub fn get(&self, index: usize) -> OffsetSample {
        OffsetSample {
            offset: self.offset[index],
            paint: self.paint[index],
        }
    }

    pub fn set(&mut self, index: usize, sample: OffsetSample) -> bool {
        let offset = if sample.offset.is_finite() {
            quantize(sample.offset.clamp(-HEIGHT_LIMIT, HEIGHT_LIMIT))
        } else {
            0.0
        };
        if self.offset[index] == offset && self.paint[index] == sample.paint {
            return false;
        }
        self.offset[index] = offset;
        self.paint.put(index, sample.paint);
        true
    }

    pub fn range(&self, square: IVec2) -> (f32, f32) {
        self.ranges[square_index(square)].unwrap_or((0.0, 0.0))
    }

    pub fn whole_range(&self) -> (f32, f32) {
        self.ranges[RANGES].unwrap_or((0.0, 0.0))
    }

    pub fn settle(&mut self) {
        self.paint.settle();
        self.ranges = ranges_of(&self.offset).0;
    }

    pub fn is_empty(&self) -> bool {
        self.offset.iter().all(|offset| *offset == 0.0)
            && self.paint.iter().all(|paint| paint == KEEP_MATERIAL)
    }

    pub(super) fn bytes(&self) -> usize {
        size_of_val(&*self.offset) + self.paint.bytes()
    }
}

#[derive(Clone, PartialEq)]
pub struct Brick {
    pub offset: Box<[i16; BRICK_SAMPLES]>,
    pub material: Box<[u8; BRICK_SAMPLES]>,
}

impl Brick {
    pub(super) const BYTES: usize = BRICK_SAMPLES * 3;

    pub fn empty() -> Self {
        Self {
            offset: Box::new([0; BRICK_SAMPLES]),
            material: Box::new([KEEP_MATERIAL; BRICK_SAMPLES]),
        }
    }

    pub fn index(at: IVec3) -> usize {
        ((at.y * BRICK_SIDE + at.z) * BRICK_SIDE + at.x) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.uniform() == Some((0, KEEP_MATERIAL))
    }

    pub fn uniform(&self) -> Option<(i16, u8)> {
        const ROW: usize = BRICK_SIDE as usize;
        let first = (self.offset[0], self.material[0]);
        let offsets = self.offset.as_chunks::<ROW>().0.iter();
        let materials = self.material.as_chunks::<ROW>().0.iter();
        offsets
            .zip(materials)
            .all(|(offsets, materials)| {
                let same = offsets
                    .iter()
                    .fold(true, |same, at| same & (*at == first.0));
                materials
                    .iter()
                    .fold(same, |same, at| same & (*at == first.1))
            })
            .then_some(first)
    }

    pub fn shared(self) -> Arc<Self> {
        match self.uniform() {
            Some((offset, material)) => Self::even(offset, material),
            None => Arc::new(self),
        }
    }

    pub fn even(offset: i16, material: u8) -> Arc<Self> {
        static KNOWN: LazyLock<Mutex<HashMap<(i16, u8), Weak<Brick>>>> =
            LazyLock::new(Mutex::default);
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(brick) = known.get(&(offset, material)).and_then(Weak::upgrade) {
            return brick;
        }
        let brick = Arc::new(Self {
            offset: Box::new([offset; BRICK_SAMPLES]),
            material: Box::new([material; BRICK_SAMPLES]),
        });
        known.insert((offset, material), Arc::downgrade(&brick));
        brick
    }
}

#[derive(Clone)]
pub enum Tile {
    Height(Arc<HeightTile>),
    Offset(Arc<OffsetTile>),
    Brick(Arc<Brick>),
    Palette(Arc<Palette>),
}

impl std::fmt::Debug for Tile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Height(_) => "Height",
            Self::Offset(_) => "Offset",
            Self::Brick(_) => "Brick",
            Self::Palette(_) => "Palette",
        })
    }
}

impl PartialEq for Tile {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Height(a), Self::Height(b)) => {
                Arc::ptr_eq(a, b) || (0..TILE_SAMPLES).all(|index| a.get(index).same(&b.get(index)))
            }
            (Self::Offset(a), Self::Offset(b)) => {
                Arc::ptr_eq(a, b) || (a.offset == b.offset && a.paint == b.paint)
            }
            (Self::Brick(a), Self::Brick(b)) => Arc::ptr_eq(a, b) || a == b,
            (Self::Palette(a), Self::Palette(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

impl Tile {
    pub fn shares(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Height(a), Self::Height(b)) => Arc::ptr_eq(a, b),
            (Self::Offset(a), Self::Offset(b)) => Arc::ptr_eq(a, b),
            (Self::Brick(a), Self::Brick(b)) => Arc::ptr_eq(a, b),
            (Self::Palette(a), Self::Palette(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Height(tile) => tile.is_empty(),
            Self::Offset(tile) => tile.is_empty(),
            Self::Brick(brick) => brick.is_empty(),
            Self::Palette(palette) => palette.is_plain(),
        }
    }

    pub fn bytes(&self) -> usize {
        match self {
            Self::Height(tile) => tile.bytes(),
            Self::Offset(tile) => tile.bytes(),
            Self::Brick(_) => Brick::BYTES,
            Self::Palette(palette) => size_of::<Palette>() + palette.entries.len() * 64,
        }
    }

    pub fn fits(&self, key: &TileKey) -> bool {
        matches!(
            (self, key),
            (Self::Height(_), TileKey::Height { .. })
                | (Self::Offset(_), TileKey::Offset { .. })
                | (Self::Brick(_), TileKey::Brick { .. })
                | (Self::Palette(_), TileKey::Palette)
        )
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Height(tile) => {
                encode_heights(&tile.height, &mut out);
                encode_bytes(tile.surface.iter(), &mut out);
                encode_bytes(tile.under.iter(), &mut out);
                encode_bytes(tile.traits.iter().map(|traits| traits.flow), &mut out);
                encode_bytes(tile.traits.iter().map(|traits| traits.sediment), &mut out);
            }
            Self::Offset(tile) => {
                encode_heights(&tile.offset, &mut out);
                encode_bytes(tile.paint.iter(), &mut out);
            }
            Self::Brick(brick) => {
                encode_offsets(&brick.offset, &mut out);
                encode_bytes(brick.material.iter().copied(), &mut out);
            }
            Self::Palette(palette) => {
                serde_json::to_writer(&mut out, &**palette).expect("written to memory");
            }
        }
        out
    }

    pub fn decode(key: &TileKey, bytes: &[u8]) -> Result<Self, TerrainDecodeError> {
        let mut at = 0;
        let tile = match key {
            TileKey::Height { .. } => {
                let mut tile = HeightTile::empty();
                decode_heights(bytes, &mut at, &mut tile.height)?;
                decode_bytes(bytes, &mut at, TILE_SAMPLES, |run, value| {
                    tile.surface.change(run, |_| value);
                })?;
                decode_bytes(bytes, &mut at, TILE_SAMPLES, |run, value| {
                    tile.under.change(run, |_| value);
                })?;
                decode_bytes(bytes, &mut at, TILE_SAMPLES, |run, flow| {
                    tile.traits
                        .change(run, |traits| GroundTraits { flow, ..traits });
                })?;
                decode_bytes(bytes, &mut at, TILE_SAMPLES, |run, sediment| {
                    tile.traits
                        .change(run, |traits| GroundTraits { sediment, ..traits });
                })?;
                tile.settle();
                Self::Height(Arc::new(tile))
            }
            TileKey::Offset { .. } => {
                let mut tile = OffsetTile::empty();
                decode_heights(bytes, &mut at, &mut tile.offset)?;
                if tile.offset.iter().any(|offset| offset.is_nan()) {
                    return Err(TerrainDecodeError::BadTile);
                }
                decode_bytes(bytes, &mut at, TILE_SAMPLES, |run, value| {
                    tile.paint.change(run, |_| value);
                })?;
                tile.settle();
                Self::Offset(Arc::new(tile))
            }
            TileKey::Brick { .. } => {
                let mut brick = Brick::empty();
                decode_offsets(bytes, &mut at, &mut brick.offset)?;
                decode_bytes(bytes, &mut at, BRICK_SAMPLES, |run, value| {
                    brick.material[run].fill(value);
                })?;
                Self::Brick(brick.shared())
            }
            TileKey::Palette => {
                let mut palette: Palette =
                    serde_json::from_slice(bytes).map_err(|_| TerrainDecodeError::BadTile)?;
                palette.mend();
                at = bytes.len();
                Self::Palette(Arc::new(palette))
            }
        };
        if at != bytes.len() {
            return Err(TerrainDecodeError::Truncated);
        }
        Ok(tile)
    }
}

fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

fn unzigzag(value: u32) -> i32 {
    ((value >> 1) as i32) ^ -((value & 1) as i32)
}

fn read_step(bytes: &[u8], at: &mut usize) -> Result<u32, TerrainDecodeError> {
    u32::try_from(read_varint(bytes, at)?).map_err(|_| TerrainDecodeError::BadTile)
}

const GAP: i32 = i32::MIN;

fn steps(value: f32) -> i32 {
    if value.is_nan() {
        GAP
    } else {
        (value * STEPS_PER_METRE).round() as i32
    }
}

const ROW: usize = TILE_SIDE as usize;

struct Rows {
    above: [i32; ROW + 1],
    here: [i32; ROW + 1],
}

impl Rows {
    fn new() -> Self {
        Self {
            above: [GAP; ROW + 1],
            here: [GAP; ROW + 1],
        }
    }

    #[inline]
    fn guess(&self, x: usize) -> i32 {
        let (left, above, corner) = (self.here[x], self.above[x + 1], self.above[x]);
        if left != GAP && above != GAP && corner != GAP {
            left + above - corner
        } else if left != GAP {
            left
        } else if above != GAP {
            above
        } else {
            0
        }
    }
}

fn encode_heights(values: &[f32; TILE_SAMPLES], out: &mut Vec<u8>) {
    out.reserve(TILE_SAMPLES);
    let mut rows = Rows::new();
    for row in values.as_chunks::<ROW>().0 {
        for (x, value) in row.iter().enumerate() {
            let value = steps(*value);
            if value == GAP {
                out.push(0);
            } else {
                push_varint(zigzag(value - rows.guess(x)) as usize + 1, out);
            }
            rows.here[x + 1] = value;
        }
        rows.above = rows.here;
    }
}

fn decode_heights(
    bytes: &[u8],
    at: &mut usize,
    out: &mut [f32; TILE_SAMPLES],
) -> Result<(), TerrainDecodeError> {
    let limit = (HEIGHT_LIMIT * STEPS_PER_METRE) as u32;
    let mut rows = Rows::new();
    for row in out.as_chunks_mut::<ROW>().0 {
        for (x, out) in row.iter_mut().enumerate() {
            let raw = read_step(bytes, at)?;
            let value = if raw == 0 {
                GAP
            } else {
                let value = rows.guess(x).wrapping_add(unzigzag(raw - 1));
                if value.unsigned_abs() > limit {
                    return Err(TerrainDecodeError::BadTile);
                }
                value
            };
            rows.here[x + 1] = value;
            *out = if value == GAP {
                f32::NAN
            } else {
                value as f32 / STEPS_PER_METRE
            };
        }
        rows.above = rows.here;
    }
    Ok(())
}

fn encode_bytes(values: impl Iterator<Item = u8>, out: &mut Vec<u8>) {
    let mut run: Option<(u8, usize)> = None;
    for value in values {
        run = match run {
            Some((known, more)) if known == value => Some((known, more + 1)),
            Some((known, more)) => {
                out.push(known);
                push_varint(more, out);
                Some((value, 0))
            }
            None => Some((value, 0)),
        };
    }
    if let Some((known, more)) = run {
        out.push(known);
        push_varint(more, out);
    }
}

fn decode_bytes(
    bytes: &[u8],
    at: &mut usize,
    count: usize,
    mut write: impl FnMut(Range<usize>, u8),
) -> Result<(), TerrainDecodeError> {
    let mut index = 0;
    while index < count {
        let value = *bytes.get(*at).ok_or(TerrainDecodeError::Truncated)?;
        *at += 1;
        let run = read_varint(bytes, at)? + 1;
        if run > count - index {
            return Err(TerrainDecodeError::BadTile);
        }
        write(index..index + run, value);
        index += run;
    }
    Ok(())
}

fn encode_offsets(values: &[i16; BRICK_SAMPLES], out: &mut Vec<u8>) {
    let mut previous = 0i32;
    let mut index = 0;
    while index < BRICK_SAMPLES {
        let value = i32::from(values[index]);
        let change = value - previous;
        if change == 0 {
            let mut run = 1;
            while index + run < BRICK_SAMPLES && i32::from(values[index + run]) == previous {
                run += 1;
            }
            out.push(0);
            push_varint(run - 1, out);
            index += run;
        } else {
            push_varint(zigzag(change) as usize, out);
            previous = value;
            index += 1;
        }
    }
}

fn decode_offsets(
    bytes: &[u8],
    at: &mut usize,
    out: &mut [i16; BRICK_SAMPLES],
) -> Result<(), TerrainDecodeError> {
    let mut previous = 0i32;
    let mut index = 0;
    while index < BRICK_SAMPLES {
        let raw = read_step(bytes, at)?;
        if raw == 0 {
            let run = read_varint(bytes, at)? + 1;
            if run > BRICK_SAMPLES - index {
                return Err(TerrainDecodeError::BadTile);
            }
            out[index..index + run].fill(previous as i16);
            index += run;
        } else {
            previous = previous.wrapping_add(unzigzag(raw));
            out[index] = i16::try_from(previous).map_err(|_| TerrainDecodeError::BadTile)?;
            index += 1;
        }
    }
    Ok(())
}
