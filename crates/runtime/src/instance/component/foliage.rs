pub mod brush;

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::instance::object::Shape;

pub const FOLIAGE_CELL: f32 = 64.0;
pub const MAX_FOLIAGE_TYPES: usize = 255;
pub const MAX_FOLIAGE_SHAPES: usize = 4;
const BLOB_VERSION: u8 = 1;
const HEADER: usize = 16;
const ROW_BYTES: usize = 1 + 6 + 8 + 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoliageShape {
    pub shape: u8,
    pub color: [f32; 3],
    pub size: [f32; 3],
    pub offset: [f32; 3],
    pub rotation: [f32; 4],
    pub sways: bool,
}

impl Default for FoliageShape {
    fn default() -> Self {
        FoliageShape {
            shape: Shape::Block as u8,
            color: [0.3, 0.5, 0.2],
            size: [1.0, 1.0, 1.0],
            offset: [0.0, 0.5, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sways: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoliageType {
    pub name: String,
    pub shapes: Vec<FoliageShape>,
    pub density: f32,
    pub scale_min: f32,
    pub scale_max: f32,
    pub align: f32,
    pub wind: f32,
    pub cull_distance: f32,
    pub shadow_distance: f32,
    pub impostor_distance: f32,
    pub trunk_radius: f32,
    pub trunk_height: f32,
    pub template: String,
    pub mesh: String,
}

impl Default for FoliageType {
    fn default() -> Self {
        FoliageType {
            name: "Bush".to_owned(),
            shapes: vec![FoliageShape::default()],
            density: 2.0,
            scale_min: 0.8,
            scale_max: 1.2,
            align: 0.0,
            wind: 0.0,
            cull_distance: 0.0,
            shadow_distance: 120.0,
            impostor_distance: 0.0,
            trunk_radius: 0.0,
            trunk_height: 0.0,
            template: String::new(),
            mesh: String::new(),
        }
    }
}

impl FoliageType {
    pub fn tree(name: &str, height: f32) -> FoliageType {
        let trunk = height * 0.45;
        FoliageType {
            name: name.to_owned(),
            shapes: vec![
                FoliageShape {
                    shape: Shape::Cylinder as u8,
                    color: [0.22, 0.13, 0.07],
                    size: [trunk, height * 0.07, height * 0.07],
                    offset: [0.0, trunk * 0.5, 0.0],
                    rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(),
                    sways: false,
                },
                FoliageShape {
                    shape: Shape::Ball as u8,
                    color: [0.10, 0.28, 0.08],
                    size: [height * 0.45, height * 0.6, height * 0.45],
                    offset: [0.0, trunk + height * 0.25, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    sways: true,
                },
            ],
            density: 1.0,
            scale_min: 0.75,
            scale_max: 1.3,
            align: 0.0,
            wind: 0.04,
            cull_distance: 0.0,
            shadow_distance: 200.0,
            impostor_distance: 160.0,
            trunk_radius: height * 0.035,
            trunk_height: trunk,
            template: String::new(),
            mesh: String::new(),
        }
    }

    pub fn sanitized(mut self) -> FoliageType {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.shapes.truncate(MAX_FOLIAGE_SHAPES);
        if self.shapes.is_empty() {
            self.shapes.push(FoliageShape::default());
        }
        for part in &mut self.shapes {
            if part.shape > 9 {
                part.shape = Shape::Block as u8;
            }
            part.color = part.color.map(|c| finite(c, 0.5).clamp(0.0, 1.0));
            part.size = part.size.map(|s| finite(s, 1.0).max(0.001));
            part.offset = part.offset.map(|o| finite(o, 0.0));
            let turn = Quat::from_array(part.rotation.map(|r| finite(r, 0.0)));
            let length = turn.length_squared();
            part.rotation = if length <= 1e-6 {
                [0.0, 0.0, 0.0, 1.0]
            } else if (length - 1.0).abs() > 1e-4 {
                turn.normalize().to_array()
            } else {
                turn.to_array()
            };
        }
        self.density = finite(self.density, 1.0).clamp(0.0, 10_000.0);
        self.scale_min = finite(self.scale_min, 1.0).max(0.01);
        self.scale_max = finite(self.scale_max, 1.0).max(self.scale_min);
        self.align = finite(self.align, 0.0).clamp(0.0, 1.0);
        self.wind = finite(self.wind, 0.0).clamp(0.0, 1.0);
        self.cull_distance = finite(self.cull_distance, 0.0).max(0.0);
        self.shadow_distance = finite(self.shadow_distance, 0.0).max(0.0);
        self.impostor_distance = finite(self.impostor_distance, 0.0).max(0.0);
        self.trunk_radius = finite(self.trunk_radius, 0.0).max(0.0);
        self.trunk_height = finite(self.trunk_height, 0.0).max(0.0);
        self
    }

    pub fn scale_of(&self, byte: u8) -> f32 {
        self.scale_min + (self.scale_max - self.scale_min) * f32::from(byte) / 255.0
    }

    pub fn scale_byte(&self, scale: f32) -> u8 {
        let span = self.scale_max - self.scale_min;
        if span <= 0.0 {
            return 0;
        }
        (((scale - self.scale_min) / span).clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn radius(&self) -> f32 {
        self.shapes
            .iter()
            .map(|p| Vec3::from_array(p.offset).length() + Vec3::from_array(p.size).length() * 0.5)
            .fold(0.0, f32::max)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct FoliageCell {
    pub x: i32,
    pub z: i32,
}

impl FoliageCell {
    pub fn of(point: Vec3) -> FoliageCell {
        FoliageCell {
            x: (point.x / FOLIAGE_CELL).floor() as i32,
            z: (point.z / FOLIAGE_CELL).floor() as i32,
        }
    }

    pub fn origin(self) -> Vec3 {
        Vec3::new(
            self.x as f32 * FOLIAGE_CELL,
            0.0,
            self.z as f32 * FOLIAGE_CELL,
        )
    }

    pub fn centre(self) -> Vec3 {
        self.origin() + Vec3::new(FOLIAGE_CELL * 0.5, 0.0, FOLIAGE_CELL * 0.5)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub kind: u8,
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellBlob(pub Arc<[u8]>);

#[derive(Debug, PartialEq, Eq)]
pub enum FoliageBlobError {
    Truncated,
    Version(u8),
    Length,
}

impl std::fmt::Display for FoliageBlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("foliage cell blob is truncated"),
            Self::Version(v) => write!(f, "foliage cell blob has unknown version {v}"),
            Self::Length => f.write_str("foliage cell blob's length doesn't match its count"),
        }
    }
}

impl std::error::Error for FoliageBlobError {}

fn snorm16(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

impl CellBlob {
    pub fn encode(cell: FoliageCell, rows: &[Placement]) -> CellBlob {
        let count = rows.len();
        let (low, high) = rows
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), r| {
                (lo.min(r.position.y), hi.max(r.position.y))
            });
        let (y_min, y_span) = if count == 0 {
            (0.0, 0.0)
        } else {
            (low, (high - low).max(0.0))
        };
        let origin = cell.origin();
        let mut out = Vec::with_capacity(HEADER + count * ROW_BYTES);
        out.push(BLOB_VERSION);
        out.extend_from_slice(&[0; 3]);
        out.extend_from_slice(&(count as u32).to_le_bytes());
        out.extend_from_slice(&y_min.to_le_bytes());
        out.extend_from_slice(&y_span.to_le_bytes());
        out.extend(rows.iter().map(|r| r.kind));
        let unit = |v: f32| ((v.clamp(0.0, 1.0)) * 65535.0).round() as u16;
        for r in rows {
            let local = r.position - origin;
            let y = if y_span > 0.0 {
                (r.position.y - y_min) / y_span
            } else {
                0.0
            };
            for v in [
                unit(local.x / FOLIAGE_CELL),
                unit(y),
                unit(local.z / FOLIAGE_CELL),
            ] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for r in rows {
            let q = r.rotation.normalize();
            let q = if q.w < 0.0 { -q } else { q };
            for v in q.to_array().map(snorm16) {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend(rows.iter().map(|r| r.scale));
        CellBlob(out.into())
    }

    pub fn len(&self) -> usize {
        if self.0.len() < HEADER {
            return 0;
        }
        u32::from_le_bytes(self.0[4..8].try_into().expect("4 bytes")) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn validate(&self) -> Result<(), FoliageBlobError> {
        let bytes = &self.0;
        if bytes.len() < HEADER {
            return Err(FoliageBlobError::Truncated);
        }
        if bytes[0] != BLOB_VERSION {
            return Err(FoliageBlobError::Version(bytes[0]));
        }
        if bytes.len() != HEADER + self.len() * ROW_BYTES {
            return Err(FoliageBlobError::Length);
        }
        Ok(())
    }

    pub fn decode(
        &self,
        cell: FoliageCell,
        mut each: impl FnMut(Placement),
    ) -> Result<(), FoliageBlobError> {
        self.validate()?;
        let bytes = &self.0;
        let count = self.len();
        let f32_at = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        let (y_min, y_span) = (f32_at(8), f32_at(12));
        let kinds = &bytes[HEADER..HEADER + count];
        let positions = &bytes[HEADER + count..HEADER + count * 7];
        let rotations = &bytes[HEADER + count * 7..HEADER + count * 15];
        let scales = &bytes[HEADER + count * 15..HEADER + count * 16];
        let u16_at = |slice: &[u8], i: usize| u16::from_le_bytes([slice[i * 2], slice[i * 2 + 1]]);
        let origin = cell.origin();
        for row in 0..count {
            let unit = |axis: usize| f32::from(u16_at(positions, row * 3 + axis)) / 65535.0;
            let position = Vec3::new(
                origin.x + unit(0) * FOLIAGE_CELL,
                y_min + unit(1) * y_span,
                origin.z + unit(2) * FOLIAGE_CELL,
            );
            let q = |i: usize| f32::from(u16_at(rotations, row * 4 + i) as i16) / 32767.0;
            let rotation = Quat::from_xyzw(q(0), q(1), q(2), q(3)).normalize();
            each(Placement {
                kind: kinds[row],
                position,
                rotation,
                scale: scales[row],
            });
        }
        Ok(())
    }

    pub fn rows(&self, cell: FoliageCell) -> Result<Vec<Placement>, FoliageBlobError> {
        let mut rows = Vec::with_capacity(self.len());
        self.decode(cell, |p| rows.push(p))?;
        Ok(rows)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoliageComponent {
    pub types: Vec<FoliageType>,
    pub cells: Arc<BTreeMap<FoliageCell, CellBlob>>,
    pub stream_distance: f32,
    pub revision: u64,
}

impl Default for FoliageComponent {
    fn default() -> Self {
        FoliageComponent {
            types: vec![FoliageType::tree("Tree", 9.0)],
            cells: Arc::default(),
            stream_distance: 0.0,
            revision: 0,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FoliageRecord {
    types: Vec<FoliageType>,
    #[serde(default)]
    cells: String,
    #[serde(default)]
    stream_distance: f32,
}

impl Serialize for FoliageComponent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FoliageRecord {
            types: self.types.clone(),
            cells: crate::instance::terrain::base64_encode_public(&self.cells_bytes()),
            stream_distance: self.stream_distance,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FoliageComponent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let record = FoliageRecord::deserialize(deserializer)?;
        let bytes =
            crate::instance::terrain::base64_decode_public(&record.cells).unwrap_or_default();
        let (cells, _) = FoliageComponent::cells_from_bytes(&bytes);
        Ok(FoliageComponent {
            types: record.types,
            cells: Arc::new(cells),
            stream_distance: record.stream_distance,
            revision: 0,
        }
        .sanitized())
    }
}

impl FoliageComponent {
    pub fn count(&self) -> usize {
        self.cells.values().map(CellBlob::len).sum()
    }

    pub fn set_cell(&mut self, cell: FoliageCell, rows: &[Placement]) {
        let cells = Arc::make_mut(&mut self.cells);
        if rows.is_empty() {
            cells.remove(&cell);
        } else {
            cells.insert(cell, CellBlob::encode(cell, rows));
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn add(&mut self, rows: impl IntoIterator<Item = Placement>) {
        let mut by_cell: BTreeMap<FoliageCell, Vec<Placement>> = BTreeMap::new();
        for row in rows {
            by_cell
                .entry(FoliageCell::of(row.position))
                .or_default()
                .push(row);
        }
        for (cell, mut new) in by_cell {
            let mut rows = self
                .cells
                .get(&cell)
                .and_then(|b| b.rows(cell).ok())
                .unwrap_or_default();
            rows.append(&mut new);
            self.set_cell(cell, &rows);
        }
    }

    pub fn retain(
        &mut self,
        near: impl Fn(FoliageCell) -> bool,
        mut remove: impl FnMut(&Placement) -> bool,
    ) -> usize {
        let cells: Vec<FoliageCell> = self.cells.keys().copied().filter(|c| near(*c)).collect();
        let mut removed = 0;
        for cell in cells {
            let Some(rows) = self.cells.get(&cell).and_then(|b| b.rows(cell).ok()) else {
                continue;
            };
            let before = rows.len();
            let kept: Vec<Placement> = rows.into_iter().filter(|r| !remove(r)).collect();
            if kept.len() != before {
                removed += before - kept.len();
                self.set_cell(cell, &kept);
            }
        }
        removed
    }

    pub fn sanitized(mut self) -> Self {
        self.types.truncate(MAX_FOLIAGE_TYPES);
        self.types = self.types.into_iter().map(FoliageType::sanitized).collect();
        self.stream_distance = if self.stream_distance.is_finite() {
            self.stream_distance.max(0.0)
        } else {
            0.0
        };
        self
    }

    pub fn kind_counts(&self) -> Vec<usize> {
        let mut counts = vec![0usize; self.types.len()];
        for blob in self.cells.values() {
            if blob.validate().is_err() {
                continue;
            }
            let count = blob.len();
            for &kind in &blob.0[HEADER..HEADER + count] {
                if let Some(slot) = counts.get_mut(kind as usize) {
                    *slot += 1;
                }
            }
        }
        counts
    }

    pub fn remove_type(&mut self, kind: usize) -> usize {
        if kind >= self.types.len() {
            return 0;
        }
        self.types.remove(kind);
        let kind = kind as u8;
        let cells: Vec<FoliageCell> = self
            .cells
            .iter()
            .filter(|(_, blob)| {
                blob.validate().is_ok()
                    && blob.0[HEADER..HEADER + blob.len()]
                        .iter()
                        .any(|&k| k >= kind)
            })
            .map(|(cell, _)| *cell)
            .collect();
        let mut removed = 0;
        for cell in cells {
            let Some(rows) = self.cells.get(&cell).and_then(|b| b.rows(cell).ok()) else {
                continue;
            };
            let before = rows.len();
            let kept: Vec<Placement> = rows
                .into_iter()
                .filter(|row| row.kind != kind)
                .map(|row| Placement {
                    kind: if row.kind > kind {
                        row.kind - 1
                    } else {
                        row.kind
                    },
                    ..row
                })
                .collect();
            removed += before - kept.len();
            self.set_cell(cell, &kept);
        }
        self.revision = self.revision.wrapping_add(1);
        removed
    }

    pub fn placement(&self, cell: FoliageCell, row: usize) -> Option<Placement> {
        self.cells.get(&cell)?.rows(cell).ok()?.get(row).copied()
    }

    pub fn edit_placement(
        &mut self,
        cell: FoliageCell,
        row: usize,
        edit: impl FnOnce(Placement) -> Option<Placement>,
    ) -> bool {
        let Some(mut rows) = self.cells.get(&cell).and_then(|b| b.rows(cell).ok()) else {
            return false;
        };
        if row >= rows.len() {
            return false;
        }
        match edit(rows[row]) {
            Some(changed) => rows[row] = changed,
            None => {
                rows.remove(row);
            }
        }
        self.set_cell(cell, &rows);
        true
    }

    pub fn types_json(&self) -> String {
        serde_json::to_string(&self.types).expect("foliage types serialize")
    }

    pub fn types_from_json(text: &str) -> Option<Vec<FoliageType>> {
        serde_json::from_str(text).ok()
    }

    pub fn cells_bytes(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(4 + self.cells.values().map(|b| 12 + b.0.len()).sum::<usize>());
        out.extend_from_slice(&(self.cells.len() as u32).to_le_bytes());
        for (cell, blob) in self.cells.iter() {
            out.extend_from_slice(&cell.x.to_le_bytes());
            out.extend_from_slice(&cell.z.to_le_bytes());
            out.extend_from_slice(&(blob.0.len() as u32).to_le_bytes());
            out.extend_from_slice(&blob.0);
        }
        out
    }

    pub fn cells_from_bytes(
        bytes: &[u8],
    ) -> (BTreeMap<FoliageCell, CellBlob>, Vec<FoliageBlobError>) {
        let mut cells = BTreeMap::new();
        let mut problems = Vec::new();
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let slice = bytes.get(at..at.checked_add(n)?)?;
            at += n;
            Some(slice)
        };
        let Some(count) = take(4).map(|b| u32::from_le_bytes(b.try_into().expect("4"))) else {
            return (cells, problems);
        };
        for _ in 0..count {
            let Some(head) = take(12) else {
                problems.push(FoliageBlobError::Truncated);
                break;
            };
            let x = i32::from_le_bytes(head[0..4].try_into().expect("4"));
            let z = i32::from_le_bytes(head[4..8].try_into().expect("4"));
            let len = u32::from_le_bytes(head[8..12].try_into().expect("4")) as usize;
            let Some(blob) = take(len) else {
                problems.push(FoliageBlobError::Truncated);
                break;
            };
            let blob = CellBlob(blob.into());
            match blob.validate() {
                Ok(()) => {
                    cells.insert(FoliageCell { x, z }, blob);
                }
                Err(error) => problems.push(error),
            }
        }
        (cells, problems)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn scatter(
    kind: u8,
    foliage: &FoliageType,
    centre: Vec3,
    half: f32,
    count: usize,
    seed: u64,
    mut ground: impl FnMut(f32, f32) -> Option<(f32, Vec3)>,
    mut keep: impl FnMut(Vec3) -> bool,
) -> Vec<Placement> {
    let mut state = seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        ((state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u64 << 24) as f32
    };
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let x = centre.x + (next() * 2.0 - 1.0) * half;
        let z = centre.z + (next() * 2.0 - 1.0) * half;
        let yaw = next() * std::f32::consts::TAU;
        let scale = next();
        let Some((y, normal)) = ground(x, z) else {
            continue;
        };
        let position = Vec3::new(x, y, z);
        if !keep(position) {
            continue;
        }
        let upright = Quat::from_rotation_y(yaw);
        let tilt = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
        let rotation = Quat::IDENTITY.slerp(tilt, foliage.align) * upright;
        out.push(Placement {
            kind,
            position,
            rotation,
            scale: (scale * 255.0).round() as u8,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(cell: FoliageCell) -> Vec<Placement> {
        let o = cell.origin();
        (0..500)
            .map(|i| Placement {
                kind: (i % 3) as u8,
                position: o + Vec3::new(
                    (i % 64) as f32 + 0.25,
                    10.0 + (i % 7) as f32,
                    (i / 8) as f32 * 0.9,
                ),
                rotation: Quat::from_rotation_y(i as f32 * 0.1)
                    * Quat::from_rotation_x(0.05 * (i % 5) as f32),
                scale: (i * 7 % 256) as u8,
            })
            .collect()
    }

    #[test]
    fn types_are_counted_removed_and_placements_edited() {
        let mut foliage = FoliageComponent {
            types: vec![
                FoliageType::tree("Oak", 9.0),
                FoliageType::default(),
                FoliageType::tree("Pine", 12.0),
            ],
            ..Default::default()
        };
        let (a, b) = (FoliageCell { x: 0, z: 0 }, FoliageCell { x: 1, z: -1 });
        foliage.set_cell(a, &rows(a));
        foliage.set_cell(b, &rows(b));
        let counts = foliage.kind_counts();
        assert_eq!(counts.iter().sum::<usize>(), 1000);
        assert_eq!(counts, vec![334, 334, 332]);

        let first = foliage.placement(a, 4).unwrap();
        assert!(foliage.edit_placement(a, 4, |p| Some(Placement { kind: 0, ..p })));
        assert_eq!(foliage.placement(a, 4).unwrap().kind, 0);
        assert_eq!(
            foliage.kind_counts()[first.kind as usize],
            counts[first.kind as usize] - 1
        );
        assert!(foliage.edit_placement(a, 4, |_| None));
        assert_eq!(foliage.count(), 999);
        assert!(!foliage.edit_placement(a, 10_000, |_| None), "no such row");

        let before = foliage.kind_counts();
        let removed = foliage.remove_type(1);
        assert_eq!(removed, before[1]);
        assert_eq!(foliage.types.len(), 2);
        assert_eq!(foliage.types[1].name, "Pine");
        assert_eq!(foliage.kind_counts(), vec![before[0], before[2]]);
    }

    #[test]
    fn cell_round_trips_within_millimetre_and_milliradian() {
        let cell = FoliageCell { x: -3, z: 7 };
        let before = rows(cell);
        let blob = CellBlob::encode(cell, &before);
        assert_eq!(
            blob.0.len(),
            HEADER + before.len() * ROW_BYTES,
            "16 bytes a placement"
        );
        let after = blob.rows(cell).unwrap();
        assert_eq!(after.len(), before.len());
        for (a, b) in before.iter().zip(&after) {
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.scale, b.scale);
            assert!(
                a.position.distance(b.position) < 0.002,
                "{:?} {:?}",
                a.position,
                b.position
            );
            assert!(a.rotation.angle_between(b.rotation) < 1e-3);
        }
    }

    #[test]
    fn cell_load_discards_invalid_records() {
        let mut foliage = FoliageComponent::default();
        foliage.add(rows(FoliageCell { x: 0, z: 0 }));
        foliage.add(rows(FoliageCell { x: 5, z: -2 }));
        assert_eq!(foliage.count(), 1000);
        let bytes = foliage.cells_bytes();
        let (cells, problems) = FoliageComponent::cells_from_bytes(&bytes);
        assert!(problems.is_empty());
        assert_eq!(cells, *foliage.cells);
        let (cells, problems) = FoliageComponent::cells_from_bytes(&bytes[..bytes.len() - 3]);
        assert_eq!(cells.len(), 1);
        assert_eq!(problems, [FoliageBlobError::Truncated]);
    }

    #[test]
    fn adding_and_removing_edit_only_cells() {
        let mut foliage = FoliageComponent::default();
        foliage.add(rows(FoliageCell { x: 0, z: 0 }));
        foliage.add(rows(FoliageCell { x: 1, z: 0 }));
        let untouched = foliage.cells[&FoliageCell { x: 1, z: 0 }].0.clone();
        let gone = foliage.retain(|c| c == FoliageCell { x: 0, z: 0 }, |r| r.kind == 0);
        assert_eq!(gone, 167);
        assert_eq!(foliage.count(), 1000 - 167);
        assert!(Arc::ptr_eq(
            &untouched,
            &foliage.cells[&FoliageCell { x: 1, z: 0 }].0
        ));
    }

    #[test]
    fn scatter_is_deterministic_and_stands_on_ground() {
        let tree = FoliageType::tree("Oak", 9.0);
        let ground = |_: f32, _: f32| Some((4.0, Vec3::Y));
        let a = scatter(0, &tree, Vec3::ZERO, 100.0, 1000, 42, ground, |_| true);
        let b = scatter(0, &tree, Vec3::ZERO, 100.0, 1000, 42, ground, |_| true);
        assert_eq!(a, b);
        assert!(
            a.iter()
                .all(|p| p.position.y == 4.0 && p.position.x.abs() <= 100.0)
        );
    }
}
