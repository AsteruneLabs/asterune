use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use asterune_platform::fs;

use super::pack::{MaterialPack, PackError};
use super::{LIBRARY_ID, MapChunk, MaterialDefinition};

pub const SHIPPED_FILE: &str = "materials/library.astmat";

static WANTED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn want(material: u8) {
    let (word, bit) = place(material);
    if word.load(Ordering::Relaxed) & bit == 0 {
        word.fetch_or(bit, Ordering::Relaxed);
    }
}

pub fn is_wanted(material: u8) -> bool {
    let (word, bit) = place(material);
    word.load(Ordering::Relaxed) & bit != 0
}

fn place(material: u8) -> (&'static AtomicU64, u64) {
    (&WANTED[usize::from(material / 64)], 1 << (material % 64))
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

pub fn files_came() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

pub fn files() -> Vec<PathBuf> {
    search_directories()
        .into_iter()
        .find_map(|directory| {
            let mut found: Vec<PathBuf> = fs::read_dir(&directory)
                .ok()?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "astmat"))
                .collect();
            found.sort();
            (!found.is_empty()).then_some(found)
        })
        .unwrap_or_default()
}

fn search_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(directory) = asterune_env::MATERIAL_LIBRARY.os() {
        directories.push(PathBuf::from(directory));
    }
    if let Ok(exe) = std::env::current_exe() {
        directories.extend(installed_directories(&exe));
    }
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        directories.push(Path::new(&manifest).join("../../engine/content/materials"));
    }
    directories.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/content/materials"));
    directories
}

fn installed_directories(exe: &Path) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let Some(exe_dir) = exe.parent() else {
        return directories;
    };
    directories.push(exe_dir.join("materials"));
    if let Some(parent) = exe_dir.parent() {
        directories.push(
            parent
                .join("share")
                .join("asterune-desktop")
                .join("materials"),
        );
        if exe_dir.file_name().is_some_and(|name| name == "MacOS") {
            directories.push(parent.join("Resources").join("materials"));
        }
    }
    directories
}

pub fn with_pictures_of(
    packs: &[MaterialPack],
    used: &BTreeSet<&str>,
) -> Result<Vec<u8>, PackError> {
    let mut packs = packs.iter().filter(|pack| pack.manifest.id == LIBRARY_ID);
    let Some(first) = packs.next() else {
        return Err(PackError::Invalid("no material library".to_owned()));
    };
    let mut manifest = first.manifest.clone();
    manifest.materials.clear();
    let mut payload = Vec::new();
    let mut named = BTreeSet::new();
    for pack in std::iter::once(first).chain(packs) {
        for (entry, material) in pack.manifest.materials.iter().enumerate() {
            if !named.insert(material.material.as_str()) {
                continue;
            }
            let mut shipped = MaterialDefinition {
                maps: Vec::new(),
                chunks: Vec::new(),
                ..material.clone()
            };
            if used.contains(material.material.as_str()) {
                shipped.maps = material.maps.clone();
                for chunk in &material.chunks {
                    let Some(bytes) = pack.map_bytes(entry, chunk.map) else {
                        continue;
                    };
                    shipped.chunks.push(MapChunk {
                        offset: payload.len() as u64,
                        ..*chunk
                    });
                    payload.extend_from_slice(bytes);
                }
            }
            manifest.materials.push(shipped);
        }
    }
    MaterialPack::encode(&manifest, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::{BlockFormat, MapKind, MaterialAttribution, MaterialManifest};

    #[test]
    fn material_search_path() {
        let directories = installed_directories(Path::new("/opt/asterune/bin/asterune-desktop"));
        assert!(directories.contains(&PathBuf::from("/opt/asterune/bin/materials")));
        assert!(directories.contains(&PathBuf::from(
            "/opt/asterune/share/asterune-desktop/materials"
        )));
    }

    #[test]
    fn material_search_path_macos_bundle() {
        let directories = installed_directories(Path::new(
            "/Applications/Asterune.app/Contents/MacOS/asterune",
        ));
        assert!(directories.contains(&PathBuf::from(
            "/Applications/Asterune.app/Contents/Resources/materials"
        )));
    }

    fn pack(materials: &[(&str, u8)]) -> MaterialPack {
        let length = BlockFormat::Bc3.mip_chain_bytes(4, 3) as u64;
        let mut payload = Vec::new();
        let mut definitions = Vec::new();
        for (name, fill) in materials {
            let mut material = MaterialDefinition::new(*name);
            material.params.roughness = 0.25;
            material.maps = vec![MapKind::Color];
            material.chunks = vec![MapChunk {
                map: MapKind::Color,
                offset: payload.len() as u64,
                length,
                format: BlockFormat::Bc3,
                size: None,
            }];
            payload.resize(payload.len() + length as usize, *fill);
            definitions.push(material);
        }
        let manifest = MaterialManifest {
            id: LIBRARY_ID.to_owned(),
            name: "Materials".to_owned(),
            description: String::new(),
            attribution: MaterialAttribution {
                license: "CC0".to_owned(),
                ..MaterialAttribution::default()
            },
            layer_size: 4,
            mip_levels: 3,
            format: BlockFormat::Bc3,
            materials: definitions,
        };
        MaterialPack::parse(&MaterialPack::encode(&manifest, &payload).unwrap()).unwrap()
    }

    #[test]
    fn shipped_library_includes_only_used_material_textures() {
        let packs = [pack(&[("Brick", 1), ("Metal", 2)]), pack(&[("Grass", 3)])];
        let bytes = with_pictures_of(&packs, &BTreeSet::from(["Brick", "Grass"])).unwrap();
        let shipped = MaterialPack::parse(&bytes).unwrap();
        let color = |name: &str| {
            let materials = &shipped.manifest.materials;
            let entry = materials
                .iter()
                .position(|one| one.material == name)
                .unwrap();
            assert_eq!(materials[entry].params.roughness, 0.25, "{name}");
            shipped
                .map_bytes(entry, MapKind::Color)
                .map(|bytes| bytes[0])
        };
        assert_eq!(color("Brick"), Some(1));
        assert_eq!(color("Metal"), None);
        assert_eq!(color("Grass"), Some(3));
    }

    #[test]
    fn material_in_two_packs_ships_from_first() {
        let packs = [pack(&[("Brick", 1)]), pack(&[("Brick", 2), ("Metal", 3)])];
        let bytes = with_pictures_of(&packs, &BTreeSet::from(["Brick"])).unwrap();
        let shipped = MaterialPack::parse(&bytes).unwrap();
        let names = shipped.manifest.materials.iter();
        let names: Vec<&str> = names.map(|one| one.material.as_str()).collect();
        assert_eq!(names, ["Brick", "Metal"]);
        assert_eq!(shipped.map_bytes(0, MapKind::Color).unwrap()[0], 1);
    }
}
