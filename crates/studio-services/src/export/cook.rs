use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use asterune_core_types::assets::{
    self, AssetKind, AssetPath, COOKED_MATERIAL_FILE, MATERIAL_FILE,
};
use asterune_game_core::instance::{ClassId, InstanceArena};
use asterune_volume::Packing;
use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::library;

#[cfg(not(target_family = "wasm"))]
mod encode;
#[cfg(target_family = "wasm")]
mod encode {
    use anyhow::{Result, bail};

    pub fn encode_texture(_: &[u8]) -> Result<Vec<u8>> {
        bail!("texture encoding is unavailable on web")
    }

    pub fn encode_vorbis(_: &[u8], _: f32, _: &str) -> Result<Vec<u8>> {
        bail!("audio encoding is unavailable on web")
    }
}
pub use encode::{encode_texture, encode_vorbis};

const COOK_VERSION: &str = "asterune-cook-2";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CookSettings {
    pub textures: bool,
    pub audio: bool,
    pub audio_quality: f32,
    pub materials: bool,
    pub tidy: bool,
}

impl CookSettings {
    pub const fn none() -> Self {
        Self {
            textures: false,
            audio: false,
            audio_quality: super::profiles::DEFAULT_AUDIO_QUALITY,
            materials: false,
            tidy: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum CookedSource {
    File(PathBuf),
    Bytes(std::sync::Arc<[u8]>),
}

#[derive(Clone, Debug)]
pub struct CookedFile {
    pub path: String,
    pub source: CookedSource,
    pub packing: Packing,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CookStamp {
    pub files: usize,
    pub bytes_in: u64,
    pub bytes_out: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub textures_compressed: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sounds_encoded: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub materials_compiled: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cached: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

pub struct Cooked {
    pub files: Vec<CookedFile>,
    pub stamp: CookStamp,
}

pub fn gpu_textures(places: &[(String, InstanceArena)]) -> HashSet<String> {
    const SURFACE_MAPS: [&str; 7] = [
        "ColorMap",
        "NormalMap",
        "MetalnessMap",
        "RoughnessMap",
        "EmissiveMask",
        "OcclusionMap",
        "MetallicRoughnessMap",
    ];
    let mut drawn = HashSet::new();
    let mut elsewhere = HashSet::new();
    let mut in_scripts = Vec::new();
    for (_, arena) in places {
        for (id, property, value) in library::references(arena) {
            let Ok(path) = AssetPath::parse(&value) else {
                continue;
            };
            if path.kind() != AssetKind::Image {
                continue;
            }
            let class = arena.get(id).map(|node| node.class);
            let on_a_mesh = match class {
                Some(ClassId::Object) => {
                    property
                        .strip_prefix(crate::library::SURFACE_MAP)
                        .is_some_and(|map| SURFACE_MAPS.contains(&map))
                        || property == "Renderable.TextureId"
                }
                _ => false,
            };
            if on_a_mesh {
                drawn.insert(path.relative());
            } else {
                elsewhere.insert(path.relative());
            }
        }
        for (_, reference) in library::script_references(arena) {
            if !in_scripts.contains(&reference) {
                in_scripts.push(reference);
            }
        }
    }
    drawn.retain(|path| {
        !elsewhere.contains(path) && !in_scripts.iter().any(|said| said.could_name(path))
    });
    drawn
}

pub fn planned_files(root: &Path, plan: &super::content::AssetPlan) -> Result<Vec<String>> {
    use super::content::Partition;
    use super::profiles::Cooking;
    let mut files = Vec::new();
    if plan.cooking == Cooking::All && plan.partition == Partition::Client {
        files = super::content::files_in(root, root)?;
    } else {
        for relative in &plan.included {
            let at = slashed_join(root, relative);
            if asterune_platform::fs::is_dir(&at) {
                files.extend(super::content::files_in(root, &at)?);
            } else if asterune_platform::fs::is_file(&at) {
                files.push(relative.clone());
            }
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn slashed_join(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_path_buf(), |at, part| at.join(part))
}

fn hidden(relative: &str) -> bool {
    relative.split('/').any(|part| part.starts_with('.'))
}

fn extension(relative: &str) -> String {
    relative
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn already_compressed(relative: &str) -> bool {
    matches!(
        extension(relative).as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "ogg"
            | "mp3"
            | "flac"
            | "mp4"
            | "m4v"
            | "mov"
            | "webm"
            | "mkv"
            | "ttf"
            | "otf"
    )
}

pub fn cook(
    root: &Path,
    files: &[String],
    gpu_textures: &HashSet<String>,
    settings: CookSettings,
    cache: Option<&Path>,
) -> Result<Cooked> {
    let mut stamp = CookStamp::default();
    let files: Vec<&String> = files
        .iter()
        .filter(|relative| !(assets::is_meta_name(relative) || (settings.tidy && hidden(relative))))
        .collect();

    let mut materials: BTreeMap<String, AssetPath> = BTreeMap::new();
    if settings.materials {
        for relative in &files {
            if let Some(folder) = relative.strip_suffix(&format!("/{MATERIAL_FILE}")) {
                let mut parts: Vec<&str> = folder.split('/').collect();
                if let Some(name) = parts.pop()
                    && let Ok(path) = AssetPath::new(AssetKind::Material, &parts, name)
                {
                    materials.insert(folder.to_owned(), path);
                }
            }
        }
    }
    let compiled: Vec<(String, Result<(Vec<u8>, bool)>)> = materials
        .par_iter()
        .map(|(folder, path)| {
            let directory = slashed_join(root, folder);
            let result = cached(cache, "material", &material_digest(&directory), || {
                let pack = asterune_project_assets::compile_material(root, path)?;
                Ok(asterune_core_types::materials::pack::MaterialPack::encode(
                    &pack.manifest,
                    pack.payload(),
                )?)
            });
            (folder.clone(), result)
        })
        .collect();
    let mut compiled_folders = HashSet::new();
    let mut extra = Vec::new();
    for (folder, result) in compiled {
        match result {
            Ok((bytes, hit)) => {
                stamp.materials_compiled += 1;
                stamp.cached += usize::from(hit);
                compiled_folders.insert(folder.clone());
                extra.push(CookedFile {
                    path: format!("{folder}/{COOKED_MATERIAL_FILE}"),
                    bytes: bytes.len() as u64,
                    source: CookedSource::Bytes(bytes.into()),
                    packing: Packing::Compress,
                });
            }
            Err(error) => stamp
                .warnings
                .push(format!("material {folder} was not compiled: {error:#}")),
        }
    }

    let outcomes: Vec<(CookedFile, Outcome, u64)> = files
        .par_iter()
        .filter(|relative| match relative.rsplit_once('/') {
            Some((folder, file)) if compiled_folders.contains(folder) => file == MATERIAL_FILE,
            _ => true,
        })
        .map(|relative| {
            let at = slashed_join(root, relative);
            let size = asterune_platform::fs::metadata(&at)
                .map(|meta| meta.len())
                .unwrap_or(0);
            let (file, outcome) = cook_one(relative, &at, size, gpu_textures, settings, cache);
            (file, outcome, size)
        })
        .collect();
    let mut cooked = Vec::with_capacity(outcomes.len() + extra.len());
    for (file, outcome, size) in outcomes {
        stamp.bytes_in += size;
        match outcome {
            Outcome::Copied => {}
            Outcome::Texture { hit } => {
                stamp.textures_compressed += 1;
                stamp.cached += usize::from(hit);
            }
            Outcome::Sound { hit } => {
                stamp.sounds_encoded += 1;
                stamp.cached += usize::from(hit);
            }
            Outcome::Kept(warning) => stamp.warnings.push(warning),
        }
        cooked.push(file);
    }
    cooked.extend(extra);
    cooked.sort_by(|left, right| left.path.cmp(&right.path));
    stamp.files = cooked.len();
    stamp.bytes_out = cooked.iter().map(|file| file.bytes).sum();
    stamp.warnings.sort();
    Ok(Cooked {
        files: cooked,
        stamp,
    })
}

enum Outcome {
    Copied,
    Texture { hit: bool },
    Sound { hit: bool },
    Kept(String),
}

fn cook_one(
    relative: &str,
    at: &Path,
    size: u64,
    gpu_textures: &HashSet<String>,
    settings: CookSettings,
    cache: Option<&Path>,
) -> (CookedFile, Outcome) {
    let copied = || CookedFile {
        path: relative.to_owned(),
        source: CookedSource::File(at.to_path_buf()),
        packing: if already_compressed(relative) {
            Packing::Store
        } else {
            Packing::Compress
        },
        bytes: size,
    };
    let kind = AssetKind::for_extension(&extension(relative));
    let texture = settings.textures
        && kind == Some(AssetKind::Image)
        && matches!(
            extension(relative).as_str(),
            "png" | "jpg" | "jpeg" | "webp"
        )
        && gpu_textures.contains(relative);
    let sound = settings.audio
        && kind == Some(AssetKind::Audio)
        && matches!(extension(relative).as_str(), "wav" | "flac");
    if !texture && !sound {
        return (copied(), Outcome::Copied);
    }
    let input = match asterune_platform::fs::read(at) {
        Ok(input) => input,
        Err(error) => return (copied(), Outcome::Kept(format!("{relative}: {error}"))),
    };
    let digest = hex(&Sha256::digest(&input));
    let made = if texture {
        cached(cache, "bc7", &digest, || encode_texture(&input)).map(|made| (made, true))
    } else {
        let quality = settings.audio_quality;
        cached(cache, &format!("vorbis-{quality:.2}"), &digest, || {
            encode_vorbis(&input, quality, &digest)
        })
        .map(|made| (made, false))
    };
    match made {
        Ok(((bytes, hit), texture)) if (bytes.len() as u64) < size || texture => {
            let file = CookedFile {
                path: relative.to_owned(),
                bytes: bytes.len() as u64,
                source: CookedSource::Bytes(bytes.into()),
                packing: if texture {
                    Packing::Compress
                } else {
                    Packing::Store
                },
            };
            let outcome = if texture {
                Outcome::Texture { hit }
            } else {
                Outcome::Sound { hit }
            };
            (file, outcome)
        }
        Ok(_) => (copied(), Outcome::Copied),
        Err(error) => (
            copied(),
            Outcome::Kept(format!("Copied {relative} without conversion: {error:#}")),
        ),
    }
}

fn cached(
    cache: Option<&Path>,
    what: &str,
    digest: &str,
    make: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<(Vec<u8>, bool)> {
    let key = hex(&Sha256::new()
        .chain_update(COOK_VERSION)
        .chain_update([0])
        .chain_update(what)
        .chain_update([0])
        .chain_update(digest)
        .finalize());
    let at = cache.map(|cache| cache.join(&key[..2]).join(&key));
    if let Some(at) = &at
        && let Ok(bytes) = asterune_platform::fs::read(at)
    {
        return Ok((bytes, true));
    }
    let bytes = make()?;
    if let Some(at) = &at {
        if let Some(parent) = at.parent() {
            let _ = asterune_platform::fs::create_dir_all(parent);
        }
        let _ = asterune_fs::atomic::write(at, &bytes);
    }
    Ok((bytes, false))
}

fn material_digest(directory: &Path) -> String {
    let mut hasher = Sha256::new();
    let mut entries: Vec<PathBuf> = asterune_platform::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    for path in entries {
        if path
            .file_name()
            .is_some_and(|name| name == COOKED_MATERIAL_FILE)
            || !asterune_platform::fs::is_file(&path)
        {
            continue;
        }
        hasher.update(path.file_name().unwrap_or_default().as_encoded_bytes());
        hasher.update([0]);
        hasher.update(asterune_platform::fs::read(&path).unwrap_or_default());
        hasher.update([0]);
    }
    hasher.update(asterune_version::VERSION);
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, alpha: u8) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x * 7) as u8, (y * 13) as u8, ((x + y) * 3) as u8, alpha])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn wav(seconds: f32, channels: u16) -> Vec<u8> {
        let rate = 22_050u32;
        let frames = (rate as f32 * seconds) as u32;
        let mut data = Vec::new();
        for frame in 0..frames {
            let sample = ((frame as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin()
                * 12_000.0) as i16;
            for _ in 0..channels {
                data.extend_from_slice(&sample.to_le_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn textures_become_bc7_with_every_mip() {
        let dds = encode_texture(&png(64, 32, 255)).unwrap();
        let parsed = asterune_texture::Dds::parse(&dds).unwrap();
        assert_eq!(parsed.format, asterune_texture::Format::Bc7);
        assert_eq!((parsed.width, parsed.height), (64, 32));
        assert_eq!(parsed.level_count(), 7, "64x32 down to 1x1");
        assert!(parsed.decode(0).is_some(), "the engine can read it back");
        assert!(
            encode_texture(&png(30, 30, 255)).is_err(),
            "not whole blocks"
        );
    }

    #[test]
    fn vorbis_conversion_preserves_channel_count() {
        let input = wav(1.0, 1);
        let digest = hex(&Sha256::digest(&input));
        let ogg = encode_vorbis(&input, 0.4, &digest).unwrap();
        assert!(ogg.starts_with(b"OggS"));
        assert!(
            ogg.len() < input.len() / 3,
            "{} from {}",
            ogg.len(),
            input.len()
        );
        let decoded = asterune_audio::decode_planar(&ogg).unwrap();
        assert_eq!(decoded.channels.len(), 1, "a mono sound stays mono");
        assert_eq!(
            ogg,
            encode_vorbis(&input, 0.4, &digest).unwrap(),
            "deterministic"
        );
    }

    #[test]
    fn mesh_cooking_caches_only_referenced_textures() {
        let root = asterune_testkit::scratch("export-cook");
        let library = root.join("assets");
        asterune_platform::fs::create_dir_all(library.join("Images")).unwrap();
        asterune_platform::fs::create_dir_all(library.join("Audio")).unwrap();
        asterune_platform::fs::write(library.join("Images/Brick.png"), png(32, 32, 255)).unwrap();
        asterune_platform::fs::write(library.join("Images/Button.png"), png(32, 32, 200)).unwrap();
        asterune_platform::fs::write(library.join("Audio/Hit.wav"), wav(0.5, 2)).unwrap();
        asterune_platform::fs::write(library.join(".DS_Store"), b"junk").unwrap();
        asterune_platform::fs::write(
            library.join("Images/Brick.png.meta.json"),
            b"{ \"source\": \"brick.psd\" }",
        )
        .unwrap();
        let files = super::super::content::files_in(&library, &library).unwrap();
        let drawn: HashSet<String> = ["Images/Brick.png".to_owned()].into();
        let settings = CookSettings {
            textures: true,
            audio: true,
            audio_quality: 0.4,
            materials: true,
            tidy: true,
        };
        let cache = root.join("cache");
        let cooked = cook(&library, &files, &drawn, settings, Some(&cache)).unwrap();
        let paths: Vec<&str> = cooked.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            ["Audio/Hit.wav", "Images/Brick.png", "Images/Button.png"]
        );
        assert_eq!(cooked.stamp.textures_compressed, 1);
        assert_eq!(cooked.stamp.sounds_encoded, 1);
        assert_eq!(cooked.stamp.cached, 0);
        let brick = &cooked.files[1];
        assert!(
            matches!(&brick.source, CookedSource::Bytes(bytes) if asterune_texture::is_dds(bytes))
        );
        assert!(
            matches!(cooked.files[2].source, CookedSource::File(_)),
            "an interface picture stays exact"
        );

        let again = cook(&library, &files, &drawn, settings, Some(&cache)).unwrap();
        assert_eq!(
            again.stamp.cached, 2,
            "the second export reuses the first's work"
        );

        let plain = cook(&library, &files, &drawn, CookSettings::none(), None).unwrap();
        assert_eq!(
            plain.files.len(),
            4,
            "without cooking everything is copied, but a sidecar never ships"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
