use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};

use glam::{IVec2, IVec3, Vec3};
use rustc_hash::FxHashSet;

use super::encoding::{push_varint, read_byte, read_u32, read_varint};
use super::features::{Feature, Features};
use super::palette::Palette;
use super::sheet::{Sheet, round};
use super::tiles::{
    BRICK_CELLS, BRICK_LEVELS, BRICK_SIDE, Brick, HEIGHT_CELL, HeightTile, Layer, NOWHERE,
    OFFSET_CELL, OffsetTile, RANGE_SIDE, TILE_SIDE, Tile, TileKey,
};
use super::{TerrainDecodeError, TerrainMaterial, fresh_generation};

pub const BLOCK_SIZE: f32 = 64.0;

pub const EDIT_REACH: f32 = 3.0;

const OFFSETS_ACROSS: i32 = (HEIGHT_CELL / OFFSET_CELL) as i32;

const EDIT_LOG: usize = 16_384;

const FIELD_VERSION: u8 = 1;

type Bounds = Option<(Vec3, Vec3)>;
type BlockKey = (i32, i32, i32);
type BrickKey = (Layer, u8, i32, i32, i32);

#[derive(Clone, Default)]
struct Block {
    bricks: BTreeMap<BrickKey, Arc<Brick>>,
    bounds: OnceLock<Bounds>,
}

impl Block {
    fn bounds(&self) -> Bounds {
        *self.bounds.get_or_init(|| {
            round(self.bricks.keys().map(|(_, level, y, z, x)| {
                let side = BRICK_SIDE as f32 * BRICK_CELLS[*level as usize];
                let min = IVec3::new(*x, *y, *z).as_vec3() * side;
                (min, min + Vec3::splat(side))
            }))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldEdit {
    pub revision: u64,
    pub key: Option<TileKey>,
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldChanges {
    pub full: bool,
    pub edits: Vec<FieldEdit>,
    pub generation: u64,
    pub revision: u64,
}

impl FieldChanges {
    pub fn is_empty(&self) -> bool {
        !self.full && self.edits.is_empty()
    }

    pub fn boxes(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.edits
            .iter()
            .filter(|edit| edit.min.cmple(edit.max).all())
            .map(|edit| reached(edit.min, edit.max))
    }

    pub fn tiles(&self) -> BTreeSet<TileKey> {
        self.edits.iter().filter_map(|edit| edit.key).collect()
    }
}

fn reached(min: Vec3, max: Vec3) -> (Vec3, Vec3) {
    (min - Vec3::splat(EDIT_REACH), max + Vec3::splat(EDIT_REACH))
}

pub struct TerrainField {
    heights: Sheet<HeightTile>,
    offsets: Sheet<OffsetTile>,
    blocks: Arc<BTreeMap<BlockKey, Arc<Block>>>,
    features: Arc<Features>,
    palette: Arc<Palette>,
    edits: VecDeque<FieldEdit>,
    floor: u64,
    revision: u64,
    generation: u64,
}

impl Default for TerrainField {
    fn default() -> Self {
        Self {
            heights: Sheet::default(),
            offsets: Sheet::default(),
            blocks: Arc::default(),
            features: Arc::default(),
            palette: Arc::default(),
            edits: VecDeque::new(),
            floor: 0,
            revision: 0,
            generation: fresh_generation(),
        }
    }
}

impl Clone for TerrainField {
    fn clone(&self) -> Self {
        Self {
            heights: self.heights.clone(),
            offsets: self.offsets.clone(),
            blocks: Arc::clone(&self.blocks),
            features: Arc::clone(&self.features),
            palette: Arc::clone(&self.palette),
            edits: VecDeque::new(),
            floor: self.revision,
            revision: self.revision,
            generation: fresh_generation(),
        }
    }
}

impl std::fmt::Debug for TerrainField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerrainField")
            .field("heights", &self.heights.len())
            .field("offsets", &self.offsets.len())
            .field("blocks", &self.blocks.len())
            .field("features", &self.features.len())
            .field("revision", &self.revision)
            .field("generation", &self.generation)
            .finish()
    }
}

impl PartialEq for TerrainField {
    fn eq(&self, other: &Self) -> bool {
        self.differing_tiles(other).is_empty()
    }
}

fn block_of(level: u8, y: i32, z: i32, x: i32) -> BlockKey {
    let across = (BLOCK_SIZE / (BRICK_SIDE as f32 * BRICK_CELLS[level as usize])) as i32;
    (
        y.div_euclid(across),
        z.div_euclid(across),
        x.div_euclid(across),
    )
}

fn span(min: f32, max: f32, size: f32) -> std::ops::RangeInclusive<i32> {
    ((min / size).floor() as i32)..=((max / size).floor() as i32)
}

impl TerrainField {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn height_tile(&self, x: i32, z: i32) -> Option<&Arc<HeightTile>> {
        self.heights.get(x, z)
    }

    pub fn offset_tile(&self, x: i32, z: i32) -> Option<&Arc<OffsetTile>> {
        self.offsets.get(x, z)
    }

    pub fn brick(&self, layer: Layer, level: usize, at: IVec3) -> Option<&Arc<Brick>> {
        let level = level as u8;
        self.blocks
            .get(&block_of(level, at.y, at.z, at.x))?
            .bricks
            .get(&(layer, level, at.y, at.z, at.x))
    }

    pub fn has_heights(&self) -> bool {
        !self.heights.is_empty()
    }

    pub fn has_bricks(&self) -> bool {
        !self.blocks.is_empty()
    }

    pub fn has_block(&self, at: IVec3) -> bool {
        self.blocks.contains_key(&(at.y, at.z, at.x))
    }

    pub fn bricks_in(&self, min: Vec3, max: Vec3) -> Vec<(Layer, usize, IVec3, &Arc<Brick>)> {
        let mut out = Vec::new();
        self.each_brick_in(min, max, |layer, level, at, kept| {
            out.push((layer, level, at, kept));
        });
        out.sort_by_key(|(layer, level, at, _)| (*layer, BRICK_LEVELS - level, at.y, at.z, at.x));
        out
    }

    pub fn each_brick_in<'f>(
        &'f self,
        min: Vec3,
        max: Vec3,
        mut found: impl FnMut(Layer, usize, IVec3, &'f Arc<Brick>),
    ) {
        let (Some((first, _)), Some((last, _))) =
            (self.blocks.first_key_value(), self.blocks.last_key_value())
        else {
            return;
        };
        if min.cmpgt(max).any() {
            return;
        }
        let mut look = |block: &'f Block| {
            for ((layer, level, y, z, x), kept) in &block.bricks {
                let at = IVec3::new(*x, *y, *z);
                let cell = BRICK_CELLS[*level as usize];
                let low = at.as_vec3() * BRICK_SIDE as f32 * cell;
                let high = low + Vec3::splat((BRICK_SIDE - 1) as f32 * cell);
                if low.cmple(max).all() && high.cmpge(min).all() {
                    found(*layer, *level as usize, at, kept);
                }
            }
        };
        let ys = span(min.y, max.y, BLOCK_SIZE);
        let ys = *ys.start().max(&first.0)..=*ys.end().min(&last.0);
        let (zs, xs) = (
            span(min.z, max.z, BLOCK_SIZE),
            span(min.x, max.x, BLOCK_SIZE),
        );
        let rows = |range: &std::ops::RangeInclusive<i32>| {
            (i64::from(*range.end()) - i64::from(*range.start()) + 1) as f64
        };
        if rows(&ys) * rows(&zs) > self.blocks.len() as f64 {
            for ((y, z, x), block) in self.blocks.iter() {
                if ys.contains(y) && zs.contains(z) && xs.contains(x) {
                    look(block);
                }
            }
        } else {
            for y in ys {
                for z in zs.clone() {
                    let row = (y, z, *xs.start())..=(y, z, *xs.end());
                    for (_, block) in self.blocks.range(row) {
                        look(block);
                    }
                }
            }
        }
    }

    pub fn tile(&self, key: &TileKey) -> Option<Tile> {
        match *key {
            TileKey::Height { z, x } => self.height_tile(x, z).cloned().map(Tile::Height),
            TileKey::Offset { z, x } => self.offset_tile(x, z).cloned().map(Tile::Offset),
            TileKey::Brick {
                layer,
                level,
                y,
                z,
                x,
            } => self
                .brick(layer, level as usize, IVec3::new(x, y, z))
                .cloned()
                .map(Tile::Brick),
            TileKey::Palette => {
                (!self.palette.is_plain()).then(|| Tile::Palette(Arc::clone(&self.palette)))
            }
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = TileKey> + '_ {
        let heights = self.heights.iter();
        let heights = heights.map(|(x, z, _)| TileKey::Height { z, x });
        let offsets = self.offsets.iter();
        let offsets = offsets.map(|(x, z, _)| TileKey::Offset { z, x });
        let bricks = self.blocks.values().flat_map(|block| {
            block
                .bricks
                .keys()
                .map(|(layer, level, y, z, x)| TileKey::Brick {
                    layer: *layer,
                    level: *level,
                    y: *y,
                    z: *z,
                    x: *x,
                })
        });
        heights.chain(offsets).chain(bricks)
    }

    pub fn tile_count(&self) -> usize {
        self.heights.len()
            + self.offsets.len()
            + self
                .blocks
                .values()
                .map(|block| block.bricks.len())
                .sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.heights.is_empty() && self.offsets.is_empty() && self.blocks.is_empty()
    }

    pub fn bytes(&self) -> usize {
        let bricks = self.blocks.values().map(|block| block.bricks.len()).sum();
        let mut seen = FxHashSet::with_capacity_and_hasher(bricks, Default::default());
        for block in self.blocks.values() {
            seen.extend(block.bricks.values().map(Arc::as_ptr));
        }
        let heights: usize = self.heights.iter().map(|(_, _, tile)| tile.bytes()).sum();
        let offsets: usize = self.offsets.iter().map(|(_, _, tile)| tile.bytes()).sum();
        heights + offsets + seen.len() * Brick::BYTES
    }

    pub fn put(&mut self, key: TileKey, tile: Option<Tile>, touched: Option<(Vec3, Vec3)>) -> bool {
        let tile = tile.filter(|tile| tile.fits(&key) && !tile.is_empty() && key.is_in_reach());
        let old = self.tile(&key);
        match (&old, &tile) {
            (None, None) => return false,
            (Some(old), Some(new)) if old == new => return false,
            _ => {}
        }
        self.revision += 1;
        match key {
            TileKey::Height { z, x } => {
                let tile = tile.and_then(|tile| match tile {
                    Tile::Height(tile) => Some(tile),
                    _ => None,
                });
                self.heights.put(x, z, tile);
            }
            TileKey::Offset { z, x } => {
                let tile = tile.and_then(|tile| match tile {
                    Tile::Offset(tile) => Some(tile),
                    _ => None,
                });
                self.offsets.put(x, z, tile);
                let near = |at: i32| at.div_euclid(OFFSETS_ACROSS);
                for z in near(z - 1)..=near(z) {
                    for x in near(x - 1)..=near(x) {
                        self.heights.look_again(x, z);
                    }
                }
            }
            TileKey::Brick {
                layer,
                level,
                y,
                z,
                x,
            } => {
                let tile = tile.and_then(|tile| match tile {
                    Tile::Brick(tile) => Some(tile),
                    _ => None,
                });
                let at = block_of(level, y, z, x);
                let blocks = Arc::make_mut(&mut self.blocks);
                let block = Arc::make_mut(blocks.entry(at).or_default());
                block.bounds = OnceLock::new();
                match tile {
                    Some(tile) => block.bricks.insert((layer, level, y, z, x), tile),
                    None => block.bricks.remove(&(layer, level, y, z, x)),
                };
                if block.bricks.is_empty() {
                    blocks.remove(&at);
                }
            }
            TileKey::Palette => {
                let palette = match tile {
                    Some(Tile::Palette(palette)) => palette,
                    _ => Arc::default(),
                };
                let same_ground = palette.lays_like(&self.palette);
                self.palette = palette;
                let (min, max) = same_ground
                    .then_some(NOWHERE)
                    .or_else(|| self.bounds())
                    .unwrap_or(NOWHERE);
                self.note(Some(key), min, max);
                return true;
            }
        }
        let (min, max) = key.bounds();
        let (min, max) = touched.map_or((min, max), |(low, high)| (min.max(low), max.min(high)));
        self.note(Some(key), min, max);
        true
    }

    fn note(&mut self, key: Option<TileKey>, min: Vec3, max: Vec3) {
        if self.edits.len() >= EDIT_LOG
            && let Some(oldest) = self.edits.pop_front()
        {
            self.floor = oldest.revision;
        }
        self.edits.push_back(FieldEdit {
            revision: self.revision,
            key,
            min,
            max,
        });
    }

    pub fn palette(&self) -> &Arc<Palette> {
        &self.palette
    }

    pub fn edit_palette(&mut self, edit: impl FnOnce(&mut Palette)) -> bool {
        let mut palette = Palette::clone(&self.palette);
        edit(&mut palette);
        self.put(
            TileKey::Palette,
            Some(Tile::Palette(Arc::new(palette))),
            None,
        )
    }

    pub fn built_in_materials(&self) -> BTreeSet<TerrainMaterial> {
        let mut found = [false; 256];
        for key in self.keys() {
            match self.tile(&key) {
                Some(Tile::Height(tile)) => {
                    for plane in [&tile.surface, &tile.under] {
                        plane
                            .iter()
                            .for_each(|index| found[usize::from(index)] = true);
                    }
                }
                Some(Tile::Offset(tile)) => {
                    tile.paint
                        .iter()
                        .for_each(|index| found[usize::from(index)] = true);
                }
                Some(Tile::Brick(brick)) => {
                    brick
                        .material
                        .iter()
                        .for_each(|index| found[usize::from(*index)] = true);
                }
                Some(Tile::Palette(_)) | None => {}
            }
        }
        for feature in self.features.iter() {
            found[usize::from(feature.material)] = true;
        }
        for rule in &self.palette.rules {
            found[usize::from(rule.material.index())] = true;
        }
        (0..=u8::MAX)
            .filter(|index| found[usize::from(*index)])
            .filter_map(TerrainMaterial::from_index)
            .filter(|material| material.is_solid())
            .map(|material| self.palette.base(material))
            .collect()
    }

    pub fn features(&self) -> &Arc<Features> {
        &self.features
    }

    pub fn set_features(&mut self, features: Vec<Feature>) -> bool {
        self.lay_features(Arc::new(Features::new(features)))
    }

    pub fn lay_features(&mut self, features: Arc<Features>) -> bool {
        if Arc::ptr_eq(&self.features, &features) || self.features == features {
            return false;
        }
        let boxes = self.features.differing(&features);
        self.features = features;
        self.revision += 1;
        for (min, max) in boxes {
            self.note(None, min, max);
        }
        true
    }

    pub fn changes_since(&self, generation: u64, revision: u64) -> FieldChanges {
        let full =
            generation != self.generation || revision < self.floor || revision > self.revision;
        let edits = if full {
            Vec::new()
        } else {
            let start = self.edits.partition_point(|edit| edit.revision <= revision);
            self.edits.range(start..).copied().collect()
        };
        FieldChanges {
            full,
            edits,
            generation: self.generation,
            revision: self.revision,
        }
    }

    pub fn differing_tiles(&self, other: &Self) -> Vec<TileKey> {
        let mut out = Vec::new();
        if !Arc::ptr_eq(&self.palette, &other.palette) && self.palette != other.palette {
            out.push(TileKey::Palette);
        }
        self.heights.compare(
            &other.heights,
            |a, b| Tile::Height(a.clone()) == Tile::Height(b.clone()),
            |x, z| out.push(TileKey::Height { z, x }),
        );
        self.offsets.compare(
            &other.offsets,
            |a, b| Tile::Offset(a.clone()) == Tile::Offset(b.clone()),
            |x, z| out.push(TileKey::Offset { z, x }),
        );
        if Arc::ptr_eq(&self.blocks, &other.blocks) {
            return out;
        }
        let empty = Block::default();
        let (mut mine, mut theirs) = (self.blocks.iter().peekable(), other.blocks.iter());
        let mut ahead = theirs.next();
        loop {
            let (mine, theirs) = match (mine.peek(), ahead) {
                (None, None) => break,
                (Some((key, _)), Some((other, _))) if key == &other => {
                    let theirs = std::mem::replace(&mut ahead, theirs.next());
                    (mine.next(), theirs)
                }
                (Some((key, _)), other) if other.is_none_or(|(other, _)| *key < other) => {
                    (mine.next(), None)
                }
                _ => (None, std::mem::replace(&mut ahead, theirs.next())),
            };
            let (mine, theirs) = (mine.map(|(_, block)| block), theirs.map(|(_, block)| block));
            if let (Some(mine), Some(theirs)) = (mine, theirs)
                && Arc::ptr_eq(mine, theirs)
            {
                continue;
            }
            let mine = &mine.map_or(&empty, |block| block).bricks;
            let theirs = &theirs.map_or(&empty, |block| block).bricks;
            let changed = mine.iter().filter(|(key, kept)| {
                let other = theirs.get(key);
                other.is_none_or(|other| !Arc::ptr_eq(kept, other) && kept != &other)
            });
            let gone = theirs.keys().filter(|key| !mine.contains_key(key));
            out.extend(
                changed
                    .map(|(key, _)| key)
                    .chain(gone)
                    .map(|&(layer, level, y, z, x)| TileKey::Brick {
                        layer,
                        level,
                        y,
                        z,
                        x,
                    }),
            );
        }
        out
    }

    pub fn differing_boxes(&self, other: &Self) -> Vec<(Vec3, Vec3)> {
        let tiles = self.differing_tiles(other);
        let mut boxes: Vec<_> = tiles
            .iter()
            .filter(|key| **key != TileKey::Palette)
            .map(TileKey::bounds)
            .collect();
        if !self.palette.lays_like(&other.palette) {
            boxes.extend(self.bounds());
            boxes.extend(other.bounds());
        }
        if !Arc::ptr_eq(&self.features, &other.features) {
            boxes.extend(self.features.differing(&other.features));
        }
        boxes
            .into_iter()
            .map(|(min, max)| reached(min, max))
            .collect()
    }

    pub fn bytes_not_shared_with(&self, other: &Self) -> usize {
        self.differing_tiles(other)
            .iter()
            .filter_map(|key| self.tile(key))
            .map(|tile| tile.bytes())
            .sum()
    }

    pub fn follow(&mut self, other: &Self, changes: &FieldChanges) {
        if changes.full {
            self.adopt(other);
            return;
        }
        let mut touched: BTreeMap<TileKey, (Vec3, Vec3)> = BTreeMap::new();
        for edit in &changes.edits {
            let Some(key) = edit.key else { continue };
            touched
                .entry(key)
                .and_modify(|(min, max)| {
                    *min = min.min(edit.min);
                    *max = max.max(edit.max);
                })
                .or_insert((edit.min, edit.max));
        }
        for (key, area) in touched {
            self.put(key, other.tile(&key), Some(area));
        }
        self.lay_features(Arc::clone(&other.features));
    }

    pub fn adopt(&mut self, other: &Self) -> usize {
        let keys = self.differing_tiles(other);
        for key in &keys {
            self.put(*key, other.tile(key), None);
        }
        self.lay_features(Arc::clone(&other.features));
        keys.len()
    }

    pub fn clear(&mut self) {
        let keys: Vec<TileKey> = self.keys().collect();
        for key in keys {
            self.put(key, None, None);
        }
    }

    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let heights = self.heights.bounds(|x, z, tile| {
            let side = TILE_SIDE as f32 * HEIGHT_CELL;
            let origin = Vec3::new(x as f32, 0.0, z as f32) * side;
            let square = RANGE_SIDE as f32 * HEIGHT_CELL;
            let (low, high) = self.offset_range(origin, origin + Vec3::new(side, 0.0, side));
            let squares = TILE_SIDE / RANGE_SIDE;
            round((0..squares * squares).filter_map(|at| {
                let at = IVec2::new(at % squares, at / squares);
                let (bottom, top) = tile.range(at)?;
                let corner = origin + Vec3::new(at.x as f32, 0.0, at.y as f32) * square;
                Some((
                    corner.with_y(bottom + low),
                    (corner + Vec3::new(square, 0.0, square)).with_y(top + high),
                ))
            }))
        });
        round(
            heights
                .into_iter()
                .chain(self.blocks.values().filter_map(|block| block.bounds())),
        )
    }

    pub fn stored_bounds(&self) -> Option<(Vec3, Vec3)> {
        let columns = |squares: Option<(IVec2, IVec2)>, cell: f32| {
            let (low, high) = squares?;
            let side = TILE_SIDE as f32 * cell;
            let (low, high) = (low.as_vec2() * side - cell, (high + 1).as_vec2() * side);
            Some((
                Vec3::new(low.x, f32::NEG_INFINITY, low.y),
                Vec3::new(high.x, f32::INFINITY, high.y),
            ))
        };
        let heights = columns(self.heights.extent(), HEIGHT_CELL);
        let offsets = columns(self.offsets.extent(), OFFSET_CELL);
        let coarsest = Vec3::splat(BRICK_CELLS[BRICK_LEVELS - 1]);
        let blocks = self.blocks.values().filter_map(|block| block.bounds());
        let bricks = blocks.map(|(min, max)| (min - coarsest, max));
        round(heights.into_iter().chain(offsets).chain(bricks))
    }

    fn offset_range(&self, min: Vec3, max: Vec3) -> (f32, f32) {
        let side = TILE_SIDE as f32 * OFFSET_CELL;
        let mut range = (0.0f32, 0.0f32);
        for z in span(min.z, max.z, side) {
            for x in span(min.x, max.x, side) {
                if let Some(tile) = self.offset_tile(x, z) {
                    let (low, high) = tile.whole_range();
                    range = (range.0.min(low), range.1.max(high));
                }
            }
        }
        range
    }

    pub fn encode_tiles(&self, keys: &[TileKey]) -> Vec<u8> {
        self.encode_batches(keys, usize::MAX)
            .pop()
            .unwrap_or_else(|| 0u32.to_le_bytes().to_vec())
    }

    pub fn encode_batches(&self, keys: &[TileKey], limit: usize) -> Vec<Vec<u8>> {
        use rayon::prelude::*;
        let encoded: Vec<Vec<u8>> = keys
            .par_iter()
            .map(|key| {
                let samples = self.tile(key).map_or_else(Vec::new, |tile| tile.encode());
                let mut out = Vec::with_capacity(samples.len() + 16);
                key.write(&mut out);
                push_varint(samples.len(), &mut out);
                out.extend_from_slice(&samples);
                out
            })
            .collect();
        let mut batches = Vec::new();
        let mut rest = &encoded[..];
        while !rest.is_empty() {
            let mut bytes = 0;
            let count = rest
                .iter()
                .take_while(|tile| {
                    let fits = bytes < limit;
                    bytes += tile.len();
                    fits
                })
                .count()
                .max(1);
            let mut out = Vec::with_capacity(4 + bytes);
            out.extend_from_slice(&(count as u32).to_le_bytes());
            for tile in &rest[..count] {
                out.extend_from_slice(tile);
            }
            batches.push(out);
            rest = &rest[count..];
        }
        batches
    }

    pub fn decode_tiles(bytes: &[u8]) -> Result<Vec<(TileKey, Option<Tile>)>, TerrainDecodeError> {
        use rayon::prelude::*;
        let mut at = 0;
        let count = read_u32(bytes, &mut at)?;
        let mut parts = Vec::new();
        for _ in 0..count {
            let key = TileKey::read(bytes, &mut at)?;
            let length = read_varint(bytes, &mut at)?;
            let end = at
                .checked_add(length)
                .filter(|end| *end <= bytes.len())
                .ok_or(TerrainDecodeError::Truncated)?;
            parts.push((key, &bytes[at..end]));
            at = end;
        }
        if at != bytes.len() {
            return Err(TerrainDecodeError::Truncated);
        }
        parts
            .into_par_iter()
            .map(|(key, samples)| {
                let tile = (!samples.is_empty())
                    .then(|| Tile::decode(&key, samples))
                    .transpose()?;
                Ok((key, tile))
            })
            .collect()
    }

    pub fn apply_tiles(&mut self, bytes: &[u8]) -> Result<(), TerrainDecodeError> {
        for (key, tile) in Self::decode_tiles(bytes)? {
            self.put(key, tile, None);
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        if self.is_empty() && self.palette.is_plain() {
            return Vec::new();
        }
        let mut keys: Vec<TileKey> = self.keys().collect();
        if !self.palette.is_plain() {
            keys.push(TileKey::Palette);
        }
        let mut out = vec![FIELD_VERSION];
        out.extend(self.encode_tiles(&keys));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TerrainDecodeError> {
        let mut field = Self::new();
        if bytes.is_empty() {
            return Ok(field);
        }
        let mut at = 0;
        let version = read_byte(bytes, &mut at)?;
        if version != FIELD_VERSION {
            return Err(TerrainDecodeError::UnsupportedVersion(version));
        }
        field.apply_tiles(&bytes[at..])?;
        field.edits.clear();
        field.floor = field.revision;
        Ok(field)
    }

    pub fn join_parts(parts: &[&[u8]]) -> Vec<u8> {
        let mut count = 0u32;
        let mut out = vec![FIELD_VERSION, 0, 0, 0, 0];
        for part in parts.iter().filter(|part| part.len() >= 4) {
            count += u32::from_le_bytes(part[..4].try_into().expect("four bytes"));
            out.extend_from_slice(&part[4..]);
        }
        out[1..5].copy_from_slice(&count.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests;
