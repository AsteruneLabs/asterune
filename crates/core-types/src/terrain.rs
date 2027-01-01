pub mod boxes;
mod encoding;
mod material;
mod palette;
mod sheet;

pub mod edit;
pub mod features;
pub mod field;
pub mod generate;
pub mod heightmap;
pub mod mesh;
pub mod picture;
pub mod plane;
pub mod query;
pub mod region;
pub mod sculpt;
pub mod shapes;
pub mod tiles;
pub mod water;

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::{IVec2, IVec3, Vec2, Vec3};
use serde::{Deserialize, Serialize};

pub use self::encoding::*;
pub use self::field::TerrainField;
pub use self::material::*;
pub use self::palette::{MOST_RUGGED, MaterialRule, Palette, PaletteEntry};

use edit::Edited;
use generate::GenerateOptions;
use heightmap::{Colormap, Heightmap, ImportOptions};
use mesh::CollisionMesh;
use query::{Floor, GroundHit, GroundSample};
use region::TerrainRegion;
use sculpt::{Brush, SculptOp};
use shapes::Shape;

#[doc(hidden)]
pub struct TerrainAlgorithms {
    pub surface_height: fn(&TerrainField, f32, f32, f32, f32) -> Option<f32>,
    pub raycast: fn(&TerrainField, Vec3, Vec3, f32) -> Option<GroundHit>,
    pub floors: fn(&TerrainField, f32, f32, f32, f32) -> Vec<Floor>,
    pub extents: fn(&TerrainField) -> Option<(Vec3, Vec3)>,
    pub fills: fn(&TerrainField, Vec3, Vec3) -> bool,
    pub sample: fn(&TerrainField, Vec3) -> GroundSample,
    pub heights: fn(&TerrainField, IVec2, IVec2) -> Vec<f32>,
    pub surface_spans: fn(&TerrainField, Vec2, Vec2) -> Vec<(f32, f32)>,
    pub collision_mesh: fn(&TerrainField, IVec3) -> CollisionMesh,
    pub lay: fn(&mut TerrainField, IVec2, IVec2, &[f32], TerrainMaterial) -> Edited,
    pub fill: fn(&mut TerrainField, &Shape, Option<TerrainMaterial>) -> Edited,
    pub sculpt: fn(&mut TerrainField, SculptOp, &Brush) -> Edited,
    pub copy: fn(&TerrainField, Vec3, Vec3) -> TerrainRegion,
    pub paste: fn(&mut TerrainField, &TerrainRegion, Vec3, bool) -> Edited,
    pub generate: fn(&mut TerrainField, &GenerateOptions, &mut dyn FnMut(f32) -> bool) -> Edited,
    pub replace_material:
        fn(&mut TerrainField, Vec3, Vec3, TerrainMaterial, TerrainMaterial) -> Edited,
    pub import_heightmap:
        fn(&mut TerrainField, &Heightmap, Option<&Colormap>, &ImportOptions) -> Edited,
    pub settle: fn(&TerrainField, &water::WaterOrder) -> water::WaterSurface,
    pub enliven: fn(
        &TerrainField,
        &water::WaterOrder,
        &std::sync::Arc<water::WaterSurface>,
    ) -> Box<dyn water::LiveWater>,
    pub trace: fn(&TerrainField, IVec2, IVec2, &water::TraceOptions) -> water::Traced,
    pub landform: fn(features::Landform, u32) -> Heightmap,
    pub decode_heightmap: fn(&[u8]) -> Result<Heightmap, String>,
    pub decode_colormap: fn(&[u8]) -> Result<Colormap, String>,
}

inventory::collect!(TerrainAlgorithms);

#[doc(hidden)]
pub fn algorithms() -> Option<&'static TerrainAlgorithms> {
    static ALGORITHMS: LazyLock<Option<&TerrainAlgorithms>> =
        LazyLock::new(|| inventory::iter::<TerrainAlgorithms>.into_iter().next());
    *ALGORITHMS
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerrainDecodeError {
    UnsupportedVersion(u8),
    Truncated,
    BadTile,
}

impl std::fmt::Display for TerrainDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported terrain version {version}")
            }
            Self::Truncated => f.write_str("terrain data ended early"),
            Self::BadTile => f.write_str("terrain data holds a tile that cannot be"),
        }
    }
}

impl std::error::Error for TerrainDecodeError {}

fn fresh_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainComponent {
    pub field: TerrainField,
}

impl Default for TerrainComponent {
    fn default() -> Self {
        Self {
            field: TerrainField::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainBytes(pub Vec<u8>);

impl TerrainBytes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for TerrainBytes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64_encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for TerrainBytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        base64_decode(&text)
            .map(Self)
            .ok_or_else(|| serde::de::Error::custom("the terrain is not base64"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerrainRecord {
    #[serde(default, skip_serializing_if = "TerrainBytes::is_empty")]
    pub field: TerrainBytes,
    #[serde(default, skip_serializing_if = "Palette::is_plain")]
    pub palette: Palette,
}

impl TerrainComponent {
    pub fn to_record(&self) -> TerrainRecord {
        TerrainRecord {
            field: if self.field.is_empty() {
                TerrainBytes::default()
            } else {
                TerrainBytes(self.field.to_bytes())
            },
            palette: Palette::clone(self.field.palette()),
        }
    }

    pub fn to_record_without_ground(&self) -> TerrainRecord {
        TerrainRecord {
            field: TerrainBytes::default(),
            palette: Palette::clone(self.field.palette()),
        }
    }

    pub fn from_record(record: &TerrainRecord) -> Result<Self, TerrainDecodeError> {
        let mut field = TerrainField::from_bytes(&record.field.0)?;
        field.edit_palette(|palette| {
            *palette = record.palette.clone();
            palette.mend();
        });
        Ok(Self { field })
    }
}
