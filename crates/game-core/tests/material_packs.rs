use std::path::{Path, PathBuf};

use asterune_game_core::instance::terrain::TerrainMaterial;
use asterune_game_core::materials::encode::decode_level;
use asterune_game_core::materials::pack::{MaterialPack, VERSION};
use asterune_game_core::materials::{BlockFormat, MapKind};

fn desktop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine")
}

fn packs() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(desktop().join("content/materials"))
        .expect("the shipped packs")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "astmat"))
        .collect();
    found.sort();
    found
}

fn authored_channels(id: &str) -> Vec<String> {
    let path = desktop().join("dev/materials").join(format!("{id}.json"));
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let definition: serde_json::Value = serde_json::from_str(&text).expect("a definition is JSON");
    definition["materials"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["channels"]
                .as_object()
                .is_some_and(|channels| !channels.is_empty())
        })
        .filter_map(|item| item["material"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn shipped_material_library_loads() {
    let packs = packs();
    assert!(!packs.is_empty(), "the library is there");
    let mut seen: Vec<String> = Vec::new();
    let mut with_channels: Vec<String> = Vec::new();
    for path in packs {
        let bytes = std::fs::read(&path).expect("readable");
        let version = u32::from_le_bytes(bytes[8..12].try_into().expect("a header"));
        assert_eq!(
            version,
            VERSION,
            "{} is at the current version",
            path.display()
        );
        let pack = MaterialPack::parse(&bytes)
            .unwrap_or_else(|error| panic!("{} loads: {error}", path.display()));
        let manifest = &pack.manifest;
        assert_eq!(manifest.id, asterune_game_core::materials::LIBRARY_ID);
        seen.extend(
            manifest
                .materials
                .iter()
                .map(|entry| entry.material.clone()),
        );
        assert!(
            !manifest.materials.is_empty(),
            "{} has materials",
            manifest.id
        );
        for material in &manifest.materials {
            if material.maps.contains(&MapKind::Normal) {
                assert!(
                    material.maps.contains(&MapKind::Height),
                    "{}/{} has a height map",
                    manifest.id,
                    material.material
                );
            }
        }
        with_channels.extend(
            manifest
                .materials
                .iter()
                .filter(|material| !material.channels.is_off())
                .map(|material| material.material.clone()),
        );
    }
    for name in authored_channels(asterune_game_core::materials::LIBRARY_ID) {
        assert!(
            with_channels.contains(&name),
            "{name} carries the channels its definition authors"
        );
    }
    let count = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), count, "no material is in two files");
}

#[test]
fn dry_ground_is_matte_near_and_far() {
    let packs: Vec<MaterialPack> = packs()
        .iter()
        .map(|path| MaterialPack::parse(&std::fs::read(path).unwrap()).unwrap())
        .collect();
    for ground in TerrainMaterial::NATURAL {
        let name = ground.name();
        if name == "Ice" {
            continue;
        }
        let (pack, entry) = packs
            .iter()
            .find_map(|pack| {
                let mut entries = pack.manifest.materials.iter();
                Some((pack, entries.position(|entry| entry.material == name)?))
            })
            .unwrap_or_else(|| panic!("{name} is in the library"));
        let surface = pack.map_bytes(entry, MapKind::Surface).unwrap();
        let factor = pack.manifest.materials[entry].params.roughness;
        let roughness = |level: u32| {
            let size = pack.manifest.layer_size;
            let start = BlockFormat::Bc1.mip_chain_bytes(size, level);
            let texels = decode_level(&surface[start..], size >> level, BlockFormat::Bc1);
            let sum: f32 = texels.iter().map(|texel| f32::from(texel[1])).sum();
            sum / texels.len() as f32 / 255.0 * factor
        };
        let (near, far) = (roughness(0), roughness(8));
        assert!(near > 0.4, "{name} is glossy close up: {near}");
        assert!(far > 0.5, "{name} is glossy at a distance: {far}");
    }
}
