use std::collections::{BTreeMap, BTreeSet};

use asterune_core_types::terrain::TerrainField;
use asterune_core_types::terrain::tiles::TileKey;

pub const REGION_SIZE: f32 = 256.0;

const REGION_MAGIC: [u8; 8] = *b"ASTREG\r\n";
const CELL_MAGIC: [u8; 8] = *b"ASTCEL\r\n";
const VERSION: u16 = 1;
const LEVEL: i32 = 3;

pub type RegionKey = (i32, i32);

pub fn region_of(tile: &TileKey) -> RegionKey {
    let (min, max) = tile.bounds();
    let part = |min: f32, max: f32| ((min + max) * 0.5 / REGION_SIZE).floor() as i32;
    (part(min.x, max.x), part(min.z, max.z))
}

pub fn region_file(region: RegionKey) -> String {
    format!("r_{}_{}.region", region.0, region.1)
}

pub fn parse_region_file(name: &str) -> Option<RegionKey> {
    let mut parts = name.strip_prefix("r_")?.strip_suffix(".region")?.split('_');
    let region = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some(region)
}

pub fn regions(field: &TerrainField) -> BTreeMap<RegionKey, Vec<TileKey>> {
    let mut out: BTreeMap<RegionKey, Vec<TileKey>> = BTreeMap::new();
    for key in field.keys() {
        out.entry(region_of(&key)).or_default().push(key);
    }
    out
}

pub fn changed_regions(current: &TerrainField, saved: &TerrainField) -> BTreeSet<RegionKey> {
    current
        .differing_tiles(saved)
        .iter()
        .filter(|key| **key != TileKey::Palette)
        .map(region_of)
        .collect()
}

pub fn encode_region(field: &TerrainField, tiles: &[TileKey]) -> Option<Vec<u8>> {
    if tiles.is_empty() {
        return None;
    }
    Some(seal(REGION_MAGIC, &field.encode_tiles(tiles)))
}

pub fn decode_region(file: &[u8]) -> Result<Vec<u8>, &'static str> {
    open(REGION_MAGIC, file)
}

pub fn field_bytes(parts: &[Vec<u8>]) -> Vec<u8> {
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    TerrainField::join_parts(&parts)
}

pub fn cell_file(x: i32, z: i32) -> String {
    format!("c_{x}_{z}.cell")
}

pub fn parse_cell_file(name: &str) -> Option<(i32, i32)> {
    let mut parts = name.strip_prefix("c_")?.strip_suffix(".cell")?.split('_');
    let cell = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some(cell)
}

pub fn encode_cell(blob: &[u8]) -> Vec<u8> {
    seal(CELL_MAGIC, blob)
}

pub fn decode_cell(file: &[u8]) -> Result<Vec<u8>, &'static str> {
    open(CELL_MAGIC, file)
}

pub fn cells_bytes(cells: &[((i32, i32), Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + cells.iter().map(|(_, b)| 12 + b.len()).sum::<usize>());
    out.extend_from_slice(&(cells.len() as u32).to_le_bytes());
    for ((x, z), blob) in cells {
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&z.to_le_bytes());
        out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        out.extend_from_slice(blob);
    }
    out
}

pub fn split_cells(bytes: &[u8]) -> Vec<((i32, i32), Vec<u8>)> {
    let mut out = Vec::new();
    let Some(count) = bytes
        .get(..4)
        .map(|b| u32::from_le_bytes(b.try_into().expect("4")))
    else {
        return out;
    };
    let mut at = 4usize;
    for _ in 0..count {
        let Some(head) = bytes.get(at..at + 12) else {
            break;
        };
        let x = i32::from_le_bytes(head[0..4].try_into().expect("4"));
        let z = i32::from_le_bytes(head[4..8].try_into().expect("4"));
        let len = u32::from_le_bytes(head[8..12].try_into().expect("4")) as usize;
        let Some(blob) = bytes.get(at + 12..at + 12 + len) else {
            break;
        };
        out.push(((x, z), blob.to_vec()));
        at += 12 + len;
    }
    out
}

fn seal(magic: [u8; 8], body: &[u8]) -> Vec<u8> {
    let compressed = zstd::bulk::compress(body, LEVEL).expect("zstd into a Vec cannot fail");
    let mut out = Vec::with_capacity(20 + compressed.len());
    out.extend_from_slice(&magic);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(&compressed);
    out
}

fn open(magic: [u8; 8], file: &[u8]) -> Result<Vec<u8>, &'static str> {
    if file.len() < 20 || file[..8] != magic {
        return Err("not a data file of this kind");
    }
    if u16::from_le_bytes([file[8], file[9]]) != VERSION {
        return Err("unsupported data file version");
    }
    let length = u64::from_le_bytes(file[12..20].try_into().expect("8"));
    if length > crate::blobs::MAX_BLOB_BYTES {
        return Err("data file length past the limit");
    }
    let body = zstd::bulk::decompress(&file[20..], length as usize)
        .map_err(|_| "data file does not decompress")?;
    if body.len() as u64 != length {
        return Err("data file length does not match its header");
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_core_types::terrain::TerrainMaterial;
    use asterune_core_types::terrain::shapes::Shape;
    use glam::{IVec2, Vec3};

    #[test]
    fn field_round_trips_through_regions() {
        let mut field = TerrainField::new();
        crate::terrain::landscape::flat(
            &mut field,
            IVec2::splat(-300),
            IVec2::splat(300),
            5.0,
            TerrainMaterial::GRASS,
        );
        let ball = |x: f32| Shape::Ball {
            center: Vec3::new(x, 200.0, 20.0),
            radius: 6.0,
        };
        let rock = Some(TerrainMaterial::ROCK);
        crate::terrain::edit::fill(&mut field, &ball(700.0), rock);
        let regions = regions(&field);
        assert_eq!(regions.len(), 16 + 1);
        let parts: Vec<Vec<u8>> = regions
            .values()
            .filter_map(|tiles| encode_region(&field, tiles))
            .map(|file| decode_region(&file).unwrap())
            .collect();
        let joined = TerrainField::from_bytes(&field_bytes(&parts)).unwrap();
        assert_eq!(joined, field);

        let mut edited = field.clone();
        crate::terrain::edit::fill(&mut edited, &ball(100.0), rock);
        let changed: Vec<RegionKey> = changed_regions(&edited, &field).into_iter().collect();
        assert_eq!(changed, [(0, 0)]);
    }

    #[test]
    fn region_files_are_named_after_place() {
        assert_eq!(region_file((1, -2)), "r_1_-2.region");
        assert_eq!(parse_region_file("r_1_-2.region"), Some((1, -2)));
        assert_eq!(parse_region_file("r_1_-2_3.region"), None);
    }

    #[test]
    fn cells_round_trip() {
        let cells = vec![((0, 0), vec![1, 2, 3]), ((-4, 9), vec![])];
        let bytes = cells_bytes(&cells);
        assert_eq!(split_cells(&bytes), cells);
        assert_eq!(decode_cell(&encode_cell(&[9, 8])).unwrap(), vec![9, 8]);
        assert_eq!(parse_cell_file(&cell_file(-3, 7)), Some((-3, 7)));
    }
}
