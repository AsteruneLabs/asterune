use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::Arc;

use asterune_game_core::instance::terrain::Palette;
use asterune_game_core::instance::terrain::tiles::{
    BRICK_SAMPLES, Brick, GroundTraits, HeightSample, HeightTile, Layer, OffsetSample, OffsetTile,
    STEPS_PER_METRE, TILE_SAMPLES, Tile, TileKey,
};
use asterune_game_core::instance::{CellBlob, FoliageCell, FoliagePlacement, InstanceComponent};
use glam::{Quat, Vec3};

pub(super) const TERRAIN: &str = "terrain";
pub(super) const FOLIAGE: &str = "foliage";
const PALETTE: &str = "palette";
const VERSION: u8 = 2;
const MAX_DELTA_BYTES: u64 = 64 << 20;
const SAME_PLACE: f32 = 0.05;

pub(super) fn tile_key(key: TileKey) -> String {
    match key {
        TileKey::Height { z, x } => format!("h:{x},{z}"),
        TileKey::Offset { z, x } => format!("o:{x},{z}"),
        TileKey::Brick {
            layer,
            level,
            y,
            z,
            x,
        } => {
            let layer = if layer == Layer::Over { 'o' } else { 'u' };
            format!("b{layer}{level}:{x},{y},{z}")
        }
        TileKey::Palette => PALETTE.to_owned(),
    }
}

pub(super) fn parse_tile_key(text: &str) -> Option<TileKey> {
    if text == PALETTE {
        return Some(TileKey::Palette);
    }
    let (kind, at) = text.split_once(':')?;
    let at: Vec<i32> = at
        .split(',')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    match (kind, at[..].as_ref()) {
        ("h", &[x, z]) => Some(TileKey::Height { z, x }),
        ("o", &[x, z]) => Some(TileKey::Offset { z, x }),
        (brick, &[x, y, z]) => {
            let layer = match brick.get(..2)? {
                "bo" => Layer::Over,
                "bu" => Layer::Under,
                _ => return None,
            };
            let level = brick[2..].parse().ok().filter(|level| *level < 3)?;
            Some(TileKey::Brick {
                layer,
                level,
                y,
                z,
                x,
            })
        }
        _ => None,
    }
}

pub(super) fn cell_key(cell: FoliageCell) -> String {
    format!("{},{}", cell.x, cell.z)
}

pub(super) fn parse_cell_key(text: &str) -> Option<FoliageCell> {
    let (x, z) = text.split_once(',')?;
    Some(FoliageCell {
        x: x.parse().ok()?,
        z: z.parse().ok()?,
    })
}

fn pack(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![VERSION];
    out.extend_from_slice(&zstd::encode_all(raw, 3).expect("zstd in memory"));
    out
}

fn unpack(delta: &[u8]) -> Option<Vec<u8>> {
    match delta.split_first()? {
        (&VERSION, packed) => {
            let mut raw = Vec::new();
            zstd::Decoder::new(packed)
                .ok()?
                .take(MAX_DELTA_BYTES + 1)
                .read_to_end(&mut raw)
                .ok()?;
            (raw.len() as u64 <= MAX_DELTA_BYTES).then_some(raw)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Sample {
    value: Option<i32>,
    looks: [u8; LOOKS],
}

const LOOKS: usize = 4;
const TERRAIN_ROW: usize = 2 + 4 + 4 + LOOKS + LOOKS;
const NO_GROUND: i32 = i32::MIN;

fn samples(key: &TileKey, tile: Option<&Tile>) -> Vec<Sample> {
    let steps = |metres: f32| (metres * STEPS_PER_METRE).round() as i32;
    match (key, tile) {
        (TileKey::Height { .. }, tile) => {
            let empty = HeightTile::empty();
            let tile = match tile {
                Some(Tile::Height(tile)) => tile,
                _ => &empty,
            };
            (0..TILE_SAMPLES)
                .map(|index| {
                    let sample = tile.get(index);
                    Sample {
                        value: sample.is_ground().then(|| steps(sample.height)),
                        looks: [
                            sample.surface,
                            sample.under,
                            sample.traits.flow,
                            sample.traits.sediment,
                        ],
                    }
                })
                .collect()
        }
        (TileKey::Offset { .. }, tile) => {
            let empty = OffsetTile::empty();
            let tile = match tile {
                Some(Tile::Offset(tile)) => tile,
                _ => &empty,
            };
            (0..TILE_SAMPLES)
                .map(|index| {
                    let sample = tile.get(index);
                    Sample {
                        value: Some(steps(sample.offset)),
                        looks: [sample.paint, 0, 0, 0],
                    }
                })
                .collect()
        }
        (TileKey::Brick { .. }, tile) => {
            let empty = Brick::empty();
            let brick = match tile {
                Some(Tile::Brick(brick)) => brick,
                _ => &empty,
            };
            (0..BRICK_SAMPLES)
                .map(|index| Sample {
                    value: Some(i32::from(brick.offset[index])),
                    looks: [brick.material[index], 0, 0, 0],
                })
                .collect()
        }
        (TileKey::Palette, _) => Vec::new(),
    }
}

fn tile_of(key: &TileKey, samples: &[Sample]) -> Option<Tile> {
    let metres = |value: i32| value as f32 / STEPS_PER_METRE;
    let tile = match key {
        TileKey::Height { .. } => {
            let mut tile = HeightTile::empty();
            for (index, sample) in samples.iter().enumerate() {
                let [surface, under, flow, sediment] = sample.looks;
                tile.set(
                    index,
                    HeightSample {
                        height: sample.value.map_or(f32::NAN, metres),
                        surface,
                        under,
                        traits: GroundTraits { flow, sediment },
                    },
                );
            }
            tile.settle();
            Tile::Height(Arc::new(tile))
        }
        TileKey::Offset { .. } => {
            let mut tile = OffsetTile::empty();
            for (index, sample) in samples.iter().enumerate() {
                tile.set(
                    index,
                    OffsetSample {
                        offset: metres(sample.value.unwrap_or(0)),
                        paint: sample.looks[0],
                    },
                );
            }
            tile.settle();
            Tile::Offset(Arc::new(tile))
        }
        TileKey::Brick { .. } => {
            let mut brick = Brick::empty();
            for (index, sample) in samples.iter().enumerate() {
                let limit = i32::from(i16::MAX);
                brick.offset[index] = sample.value.unwrap_or(0).clamp(-limit, limit) as i16;
                brick.material[index] = sample.looks[0];
            }
            Tile::Brick(brick.shared())
        }
        TileKey::Palette => return None,
    };
    (!tile.is_empty()).then_some(tile)
}

fn palette_of(tile: Option<&Tile>) -> Palette {
    match tile {
        Some(Tile::Palette(palette)) => Palette::clone(palette),
        _ => Palette::default(),
    }
}

pub(super) fn terrain_delta(
    key: &TileKey,
    before: Option<&Tile>,
    after: Option<&Tile>,
) -> Option<Vec<u8>> {
    if *key == TileKey::Palette {
        let ends = [palette_of(before), palette_of(after)];
        return (ends[0] != ends[1])
            .then(|| pack(&serde_json::to_vec(&ends).expect("written to memory")));
    }
    let mut raw = Vec::new();
    let pairs = samples(key, before)
        .into_iter()
        .zip(samples(key, after))
        .enumerate();
    for (index, (was, now)) in pairs {
        if was == now {
            continue;
        }
        raw.extend_from_slice(&(index as u16).to_le_bytes());
        raw.extend_from_slice(&was.value.unwrap_or(NO_GROUND).to_le_bytes());
        raw.extend_from_slice(&now.value.unwrap_or(NO_GROUND).to_le_bytes());
        raw.extend_from_slice(&was.looks);
        raw.extend_from_slice(&now.looks);
    }
    (!raw.is_empty()).then(|| pack(&raw))
}

fn apply_terrain(
    key: &TileKey,
    tile: &mut Option<Tile>,
    delta: &[u8],
    invert: bool,
) -> Result<(), String> {
    let raw = unpack(delta).ok_or("an unreadable terrain delta")?;
    if *key == TileKey::Palette {
        let [mut was, mut now]: [Palette; 2] =
            serde_json::from_slice(&raw).map_err(|_| "an unreadable palette")?;
        if invert {
            std::mem::swap(&mut was, &mut now);
        }
        let mut palette = palette_of(tile.as_ref());
        let known: BTreeSet<u8> = was
            .entries
            .keys()
            .chain(now.entries.keys())
            .copied()
            .collect();
        for index in known {
            let entry = now.entries.get(&index);
            if was.entries.get(&index) == entry {
                continue;
            }
            match entry {
                Some(entry) => palette.entries.insert(index, entry.clone()),
                None => palette.entries.remove(&index),
            };
        }
        if was.rules != now.rules {
            palette.rules = now.rules;
        }
        palette.mend();
        *tile = (!palette.is_plain()).then(|| Tile::Palette(Arc::new(palette)));
        return Ok(());
    }
    if raw.len() % TERRAIN_ROW != 0 {
        return Err("invalid terrain delta length".into());
    }
    let mut samples = samples(key, tile.as_ref());
    for row in raw.as_chunks::<TERRAIN_ROW>().0 {
        let value = |at: usize| {
            let value = i32::from_le_bytes([row[at], row[at + 1], row[at + 2], row[at + 3]]);
            (value != NO_GROUND).then_some(value)
        };
        let looks = |at: usize| -> [u8; LOOKS] { row[at..at + LOOKS].try_into().expect("looks") };
        let (mut was, mut now) = (
            Sample {
                value: value(2),
                looks: looks(10),
            },
            Sample {
                value: value(6),
                looks: looks(10 + LOOKS),
            },
        );
        if invert {
            std::mem::swap(&mut was, &mut now);
        }
        let index = usize::from(u16::from_le_bytes([row[0], row[1]]));
        let Some(slot) = samples.get_mut(index) else {
            return Err("terrain delta index out of tile bounds".into());
        };
        slot.value = match (slot.value, was.value, now.value) {
            (Some(held), Some(was), Some(now)) => {
                let moved = i64::from(held) + i64::from(now) - i64::from(was);
                let limit = i64::from(i32::MAX);
                Some(moved.clamp(-limit, limit) as i32)
            }
            (_, _, now) => now,
        };
        for look in 0..LOOKS {
            if was.looks[look] != now.looks[look] {
                slot.looks[look] = now.looks[look];
            }
        }
    }
    *tile = tile_of(key, &samples);
    Ok(())
}

fn placements(cell: FoliageCell, blob: Option<&CellBlob>) -> Vec<FoliagePlacement> {
    blob.and_then(|blob| blob.rows(cell).ok())
        .unwrap_or_default()
}

const ROW: usize = 1 + 12 + 16 + 1;

fn write_row(raw: &mut Vec<u8>, row: &FoliagePlacement) {
    raw.push(row.kind);
    for value in row
        .position
        .to_array()
        .into_iter()
        .chain(row.rotation.to_array())
    {
        raw.extend_from_slice(&value.to_le_bytes());
    }
    raw.push(row.scale);
}

fn read_row(bytes: &[u8]) -> FoliagePlacement {
    let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
    FoliagePlacement {
        kind: bytes[0],
        position: Vec3::new(float(1), float(5), float(9)),
        rotation: Quat::from_xyzw(float(13), float(17), float(21), float(25)),
        scale: bytes[29],
    }
}

fn nearest(rows: &[FoliagePlacement], like: &FoliagePlacement) -> Option<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.kind == like.kind)
        .map(|(index, row)| (index, row.position.distance(like.position)))
        .filter(|(_, distance)| *distance <= SAME_PLACE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

pub(super) fn foliage_delta(
    cell: FoliageCell,
    before: Option<&CellBlob>,
    after: Option<&CellBlob>,
) -> Option<Vec<u8>> {
    let mut gone = placements(cell, before);
    let mut added = Vec::new();
    for row in placements(cell, after) {
        match nearest(&gone, &row) {
            Some(index) if gone[index].scale == row.scale => {
                gone.swap_remove(index);
            }
            _ => added.push(row),
        }
    }
    if gone.is_empty() && added.is_empty() {
        return None;
    }
    let mut raw = Vec::with_capacity(8 + (gone.len() + added.len()) * ROW);
    for rows in [&gone, &added] {
        raw.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        for row in rows.iter() {
            write_row(&mut raw, row);
        }
    }
    Some(pack(&raw))
}

pub(super) fn apply_foliage_delta(
    cells: &mut BTreeMap<FoliageCell, CellBlob>,
    cell: FoliageCell,
    delta: &[u8],
    invert: bool,
) -> Result<(), String> {
    let raw = unpack(delta).ok_or("an unreadable foliage delta")?;
    let mut at = 0;
    let mut lists: [Vec<FoliagePlacement>; 2] = [Vec::new(), Vec::new()];
    for list in &mut lists {
        let count = raw
            .get(at..at + 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("4 bytes")) as usize)
            .ok_or("a foliage delta cut short")?;
        at += 4;
        let bytes = raw
            .get(at..at + count * ROW)
            .ok_or("a foliage delta cut short")?;
        list.extend(bytes.as_chunks::<ROW>().0.iter().map(|row| read_row(row)));
        at += count * ROW;
    }
    let [gone, added] = lists;
    let (gone, added) = if invert { (added, gone) } else { (gone, added) };
    let mut rows = placements(cell, cells.get(&cell));
    for row in &gone {
        if let Some(index) = nearest(&rows, row) {
            rows.swap_remove(index);
        }
    }
    rows.extend(added);
    if rows.is_empty() {
        cells.remove(&cell);
    } else {
        cells.insert(cell, CellBlob::encode(cell, &rows));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum RegionCells {
    Terrain(TileKey, Option<Tile>),
    Foliage(FoliageCell, Option<CellBlob>),
}

impl RegionCells {
    pub(super) fn of(component: &InstanceComponent, kind: &str, key: &str) -> Option<Self> {
        match (component, kind) {
            (InstanceComponent::Terrain(terrain), TERRAIN) => {
                let key = parse_tile_key(key)?;
                Some(Self::Terrain(key, terrain.field.tile(&key)))
            }
            (InstanceComponent::Foliage(foliage), FOLIAGE) => {
                let cell = parse_cell_key(key)?;
                Some(Self::Foliage(cell, foliage.cells.get(&cell).cloned()))
            }
            _ => None,
        }
    }

    pub(super) fn empty(kind: &str, key: &str) -> Option<Self> {
        match kind {
            TERRAIN => Some(Self::Terrain(parse_tile_key(key)?, None)),
            FOLIAGE => Some(Self::Foliage(parse_cell_key(key)?, None)),
            _ => None,
        }
    }

    pub(super) fn apply(&mut self, delta: &[u8], invert: bool) -> Result<(), String> {
        match self {
            Self::Terrain(key, tile) => apply_terrain(key, tile, delta, invert),
            Self::Foliage(cell, blob) => {
                let mut cells: BTreeMap<FoliageCell, CellBlob> =
                    blob.take().map(|blob| (*cell, blob)).into_iter().collect();
                let applied = apply_foliage_delta(&mut cells, *cell, delta, invert);
                *blob = cells.remove(cell);
                applied
            }
        }
    }

    pub(super) fn write(&self, component: &mut InstanceComponent) -> Option<&'static str> {
        match (self, component) {
            (Self::Terrain(key, tile), InstanceComponent::Terrain(terrain)) => terrain
                .field
                .put(*key, tile.clone(), None)
                .then_some("Ground"),
            (Self::Foliage(cell, blob), InstanceComponent::Foliage(foliage)) => {
                if foliage.cells.get(cell) == blob.as_ref() {
                    return None;
                }
                let cells = Arc::make_mut(&mut foliage.cells);
                match blob {
                    Some(blob) => cells.insert(*cell, blob.clone()),
                    None => cells.remove(cell),
                };
                foliage.revision = foliage.revision.wrapping_add(1);
                Some("FoliageCells")
            }
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) struct Waiting {
    pub base: RegionCells,
    pub deltas: std::collections::VecDeque<Vec<u8>>,
}

impl Waiting {
    pub(super) fn content(&self) -> Result<RegionCells, String> {
        let mut cells = self.base.clone();
        for delta in &self.deltas {
            cells.apply(delta, false)?;
        }
        Ok(cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::instance::terrain::tiles::KEEP_MATERIAL;

    const HEIGHT: TileKey = TileKey::Height { z: 3, x: -2 };

    fn heights(at_seven: f32, surface: u8) -> Tile {
        let mut tile = HeightTile::empty();
        for index in 0..20 {
            tile.set(
                index,
                HeightSample {
                    height: if index == 7 { at_seven } else { 1.0 },
                    surface,
                    under: 1,
                    traits: GroundTraits::default(),
                },
            );
        }
        tile.settle();
        Tile::Height(Arc::new(tile))
    }

    fn seven(tile: &Option<Tile>) -> HeightSample {
        match tile {
            Some(Tile::Height(tile)) => tile.get(7),
            _ => panic!("no heights"),
        }
    }

    #[test]
    fn delta_that_unpacks_past_limit_is_rejected() {
        let zeros = |bytes| pack(&vec![0; bytes]);
        let limit = MAX_DELTA_BYTES as usize;
        assert!(zeros(limit).len() < 64 << 10);
        assert_eq!(unpack(&zeros(limit)).map(|raw| raw.len()), Some(limit));
        assert!(unpack(&zeros(limit + 1)).is_none());
        let refused = apply_terrain(&HEIGHT, &mut None, &zeros(limit + 1), false);
        assert!(refused.unwrap_err().contains("unreadable"));
    }

    #[test]
    fn concurrent_raises_add_up() {
        let (base, raised) = (heights(1.0, 1), heights(1.5, 1));
        let delta = terrain_delta(&HEIGHT, Some(&base), Some(&raised)).unwrap();
        let mut tile = Some(raised);
        apply_terrain(&HEIGHT, &mut tile, &delta, false).unwrap();
        assert_eq!(seven(&tile).height, 2.0);
        apply_terrain(&HEIGHT, &mut tile, &delta, true).unwrap();
        assert_eq!(seven(&tile).height, 1.5);
        assert!(terrain_delta(&HEIGHT, Some(&base), Some(&base)).is_none());
    }

    #[test]
    fn delta_clamps_to_sample_limit() {
        let row = |was: i32, now: i32| {
            let mut raw = 7u16.to_le_bytes().to_vec();
            raw.extend_from_slice(&was.to_le_bytes());
            raw.extend_from_slice(&now.to_le_bytes());
            raw.extend_from_slice(&[0; LOOKS * 2]);
            pack(&raw)
        };
        for (delta, up) in [
            (row(i32::MIN + 1, i32::MAX), true),
            (row(i32::MAX, i32::MIN + 1), false),
        ] {
            let mut tile = Some(heights(1.0, 1));
            apply_terrain(&HEIGHT, &mut tile, &delta, false).unwrap();
            let height = seven(&tile).height;
            assert!(height.is_finite() && (height > 1.0) == up, "{height}");
        }
    }

    #[test]
    fn terrain_raise_preserves_concurrent_paint() {
        let delta = terrain_delta(&HEIGHT, Some(&heights(1.0, 1)), Some(&heights(1.5, 1))).unwrap();
        let mut tile = Some(heights(1.0, 4));
        apply_terrain(&HEIGHT, &mut tile, &delta, false).unwrap();
        assert_eq!((seven(&tile).height, seven(&tile).surface), (1.5, 4));
    }

    #[test]
    fn refused_new_tile_is_removed() {
        let delta = terrain_delta(&HEIGHT, None, Some(&heights(1.0, 1))).unwrap();
        let mut tile = None;
        apply_terrain(&HEIGHT, &mut tile, &delta, false).unwrap();
        assert_eq!(tile, Some(heights(1.0, 1)));
        apply_terrain(&HEIGHT, &mut tile, &delta, true).unwrap();
        assert_eq!(tile, None);
    }

    #[test]
    fn brick_and_offset_deltas_keep_every_sample() {
        let mut brick = Brick::empty();
        let mut offsets = OffsetTile::empty();
        for index in 0..500 {
            brick.offset[index] = index as i16 * 13 - 2000;
            brick.material[index] = (index % 9) as u8;
            offsets.set(
                index,
                OffsetSample {
                    offset: index as f32 * -0.25,
                    paint: if index % 2 == 0 { 3 } else { KEEP_MATERIAL },
                },
            );
        }
        offsets.settle();
        for (key, tile) in [
            (
                TileKey::brick(Layer::Over, 2, glam::IVec3::new(-1, 5, 9)),
                Tile::Brick(Arc::new(brick)),
            ),
            (
                TileKey::Offset { z: 0, x: 0 },
                Tile::Offset(Arc::new(offsets)),
            ),
        ] {
            let delta = terrain_delta(&key, None, Some(&tile)).unwrap();
            let mut made = None;
            apply_terrain(&key, &mut made, &delta, false).unwrap();
            assert_eq!(made, Some(tile));
            assert_eq!(parse_tile_key(&tile_key(key)), Some(key));
        }
    }

    #[test]
    fn foliage_adds_and_removes_by_place() {
        let cell = FoliageCell { x: 2, z: -3 };
        let origin = cell.origin();
        let at = |x: f32, z: f32, kind: u8| FoliagePlacement {
            kind,
            position: origin + Vec3::new(x, 1.0, z),
            rotation: Quat::IDENTITY,
            scale: 128,
        };
        let before = CellBlob::encode(cell, &[at(1.0, 1.0, 0), at(3.0, 3.0, 1)]);
        let after = CellBlob::encode(cell, &[at(1.0, 1.0, 0), at(5.0, 5.0, 0)]);
        let delta = foliage_delta(cell, Some(&before), Some(&after)).unwrap();
        let theirs = CellBlob::encode(cell, &[at(1.0, 1.0, 0), at(3.0, 3.0, 1), at(7.0, 7.0, 1)]);
        let mut cells = BTreeMap::from([(cell, theirs)]);
        apply_foliage_delta(&mut cells, cell, &delta, false).unwrap();
        let mut rows = cells[&cell].rows(cell).unwrap();
        rows.sort_by(|a, b| a.position.x.total_cmp(&b.position.x));
        let places: Vec<(u8, f32)> = rows
            .iter()
            .map(|row| (row.kind, (row.position.x - origin.x).round()))
            .collect();
        assert_eq!(places, vec![(0, 1.0), (0, 5.0), (1, 7.0)]);
        assert!(foliage_delta(cell, Some(&before), Some(&before)).is_none());
    }

    #[test]
    fn keys_round_trip() {
        assert_eq!(
            parse_cell_key(&cell_key(FoliageCell { x: -1, z: 9 })),
            Some(FoliageCell { x: -1, z: 9 })
        );
    }
}
