pub mod encode;
pub mod height;
pub mod library;
pub mod mips;
pub mod pack;

pub use asterune_game_protocol::MaterialChannels;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetKind, AssetPath, SCHEME};
use crate::enums;

pub const LIBRARY_ID: &str = "materials";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MapKind {
    Color,
    Normal,
    Surface,
    Height,
}

impl MapKind {
    pub const ALL: [Self; 4] = [Self::Color, Self::Normal, Self::Surface, Self::Height];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Normal => "normal",
            Self::Surface => "surface",
            Self::Height => "height",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialParams {
    pub tiling: f32,
    pub normal_strength: f32,
    pub detail_strength: f32,
    pub detail_tiling: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub reflectance: f32,
    pub emission: f32,
    pub brightness: f32,
    pub color_influence: f32,
    pub far_tiling: f32,
    pub far_distance: f32,
    pub wang_tiles: u32,
}

impl Default for MaterialParams {
    fn default() -> Self {
        Self {
            tiling: 0.28,
            normal_strength: 1.0,
            detail_strength: 0.0,
            detail_tiling: 8.0,
            roughness: 1.0,
            metallic: 1.0,
            reflectance: 0.0,
            emission: 0.0,
            brightness: 1.0,
            color_influence: 1.0,
            far_tiling: 0.0,
            far_distance: 220.0,
            wang_tiles: 0,
        }
    }
}

pub const EMISSIVE_NITS_PER_SCENE_UNIT: f32 = 1000.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialDefinition {
    pub material: String,
    pub maps: Vec<MapKind>,
    #[serde(default)]
    pub params: MaterialParams,
    #[serde(default, skip_serializing_if = "MaterialChannels::is_off")]
    pub channels: MaterialChannels,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chunks: Vec<MapChunk>,
}

impl MaterialDefinition {
    pub fn new(material: impl Into<String>) -> Self {
        Self {
            material: material.into(),
            maps: Vec::new(),
            params: MaterialParams::default(),
            channels: MaterialChannels::default(),
            chunks: Vec::new(),
        }
    }

    pub fn has_map(&self, kind: MapKind) -> bool {
        self.maps.contains(&kind)
    }

    pub fn chunk(&self, kind: MapKind) -> Option<&MapChunk> {
        self.chunks.iter().find(|chunk| chunk.map == kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapChunk {
    pub map: MapKind,
    pub offset: u64,
    pub length: u64,
    #[serde(default)]
    pub format: BlockFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
}

impl MapChunk {
    pub fn extent(&self, pack: &MaterialManifest) -> (u32, u32) {
        match self.size {
            Some(size) => (size, size.max(1).ilog2() + 1),
            None => (pack.layer_size, pack.mip_levels),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialAttribution {
    pub author: String,
    pub license: String,
    pub license_url: String,
    pub source_url: String,
    pub notice: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub attribution: MaterialAttribution,
    pub layer_size: u32,
    pub mip_levels: u32,
    #[serde(default)]
    pub format: BlockFormat,
    pub materials: Vec<MaterialDefinition>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockFormat {
    #[default]
    Bc3,
    Bc1,
    Bc4,
}

impl BlockFormat {
    pub fn block_bytes(self) -> u32 {
        match self {
            Self::Bc3 => 16,
            Self::Bc1 | Self::Bc4 => 8,
        }
    }

    pub fn mip_chain_bytes(self, layer_size: u32, mip_levels: u32) -> usize {
        (0..mip_levels)
            .map(|level| {
                let size = (layer_size >> level).max(1);
                let blocks = size.div_ceil(4).max(1);
                (blocks * blocks * self.block_bytes()) as usize
            })
            .sum()
    }
}

impl MaterialManifest {
    pub fn find(&self, material: &str) -> Option<&MaterialDefinition> {
        self.materials
            .iter()
            .find(|entry| entry.material == material)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty() {
            return Err("material pack has no id".into());
        }
        let project_material = self.id.starts_with(SCHEME)
            && AssetPath::parse(&self.id).is_ok_and(|path| path.kind() == AssetKind::Material);
        if !project_material
            && !self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(format!(
                "material pack id {:?} must be lowercase kebab-case",
                self.id
            ));
        }
        if self.attribution.license.is_empty() {
            return Err(format!("material pack {:?} declares no licence", self.id));
        }
        if self.layer_size == 0 || !self.layer_size.is_power_of_two() {
            return Err(format!(
                "material pack {:?} layer size {} must be a power of two",
                self.id, self.layer_size
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for entry in &self.materials {
            if entry.material.is_empty() {
                return Err(format!(
                    "material pack {:?} has an unnamed material",
                    self.id
                ));
            }
            if !seen.insert(entry.material.as_str()) {
                return Err(format!(
                    "material pack {:?} names {:?} twice",
                    self.id, entry.material
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedMaterial<'a> {
    pub pack: &'a MaterialManifest,
    pub entry: usize,
}

impl<'a> ResolvedMaterial<'a> {
    pub fn definition(&self) -> &'a MaterialDefinition {
        &self.pack.materials[self.entry]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialLibrary {
    built_in: Option<MaterialManifest>,
    assets: Vec<MaterialManifest>,
}

impl MaterialLibrary {
    pub fn new(built_in: Option<MaterialManifest>, mut assets: Vec<MaterialManifest>) -> Self {
        assets.retain(|asset| !asset.materials.is_empty());
        assets.sort_by(|a, b| a.id.cmp(&b.id));
        assets.dedup_by(|a, b| a.id == b.id);
        Self { built_in, assets }
    }

    pub fn built_in(&self) -> Option<&MaterialManifest> {
        self.built_in.as_ref()
    }

    pub fn assets(&self) -> &[MaterialManifest] {
        &self.assets
    }

    pub fn is_empty(&self) -> bool {
        self.built_in.is_none() && self.assets.is_empty()
    }

    pub fn asset(&self, id: &str) -> Option<&MaterialManifest> {
        self.assets.iter().find(|asset| asset.id == id)
    }

    pub fn asset_index(&self, id: &str) -> Option<usize> {
        self.assets.iter().position(|asset| asset.id == id)
    }

    pub fn resolve(&self, asset: &str, material: u8) -> Option<ResolvedMaterial<'_>> {
        if !asset.is_empty()
            && let Some(pack) = self.asset(asset)
        {
            return Some(ResolvedMaterial { pack, entry: 0 });
        }
        let name = enums::MATERIALS.get(usize::from(material))?.0;
        let pack = self.built_in.as_ref()?;
        let entry = pack.materials.iter().position(|e| e.material == name)?;
        Some(ResolvedMaterial { pack, entry })
    }

    pub fn material_count(&self) -> usize {
        self.built_in
            .as_ref()
            .map_or(0, |pack| pack.materials.len())
            + self.assets.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, materials: &[&str]) -> MaterialManifest {
        MaterialManifest {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            attribution: MaterialAttribution {
                license: "CC0-1.0".into(),
                ..Default::default()
            },
            layer_size: 1024,
            mip_levels: 11,
            format: BlockFormat::Bc3,
            materials: materials
                .iter()
                .map(|name| {
                    let mut entry = MaterialDefinition::new(*name);
                    entry.maps = vec![MapKind::Color];
                    entry
                })
                .collect(),
        }
    }

    fn id_of(name: &str) -> u8 {
        enums::material_id(name).expect("a built-in material")
    }

    #[test]
    fn plain_part_resolves_to_built_in() {
        let library = MaterialLibrary::new(Some(manifest(LIBRARY_ID, &["Brick", "Wood"])), vec![]);
        let brick = library.resolve("", id_of("Brick")).expect("brick resolves");
        assert_eq!(brick.pack.id, LIBRARY_ID);
        assert_eq!(brick.definition().material, "Brick");
    }

    #[test]
    fn project_material_overrides_built_in() {
        let asset = "asset://Materials/Mossy Brick";
        let library = MaterialLibrary::new(
            Some(manifest(LIBRARY_ID, &["Brick"])),
            vec![manifest(asset, &["Brick"])],
        );
        let resolved = library.resolve(asset, id_of("Wood")).expect("resolves");
        assert_eq!(resolved.pack.id, asset);
    }

    #[test]
    fn missing_project_material_falls_back_to_built_in() {
        let library = MaterialLibrary::new(Some(manifest(LIBRARY_ID, &["Brick"])), vec![]);
        let brick = library
            .resolve("asset://Materials/Gone", id_of("Brick"))
            .expect("resolves");
        assert_eq!(brick.pack.id, LIBRARY_ID);
    }

    #[test]
    fn material_missing_from_library_resolves_to_none() {
        let library = MaterialLibrary::new(Some(manifest(LIBRARY_ID, &["Brick"])), vec![]);
        assert!(library.resolve("", id_of("Cobblestone")).is_none());
    }

    #[test]
    fn asset_order_independent_of_argument_order() {
        let one = MaterialLibrary::new(
            None,
            vec![manifest("b", &["Brick"]), manifest("a", &["Wood"])],
        );
        let two = MaterialLibrary::new(
            None,
            vec![manifest("a", &["Wood"]), manifest("b", &["Brick"])],
        );
        assert_eq!(one, two);
        assert_eq!(one.asset_index("b"), Some(1));
    }

    #[test]
    fn manifest_without_licence_rejected() {
        let mut pack = manifest("nordic", &["Brick"]);
        pack.attribution.license.clear();
        assert!(pack.validate().is_err());
    }

    #[test]
    fn manifest_with_duplicate_material_rejected() {
        let pack = manifest("nordic", &["Brick", "Brick"]);
        assert!(pack.validate().is_err());
    }
}
