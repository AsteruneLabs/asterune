pub mod assets;
pub mod builtin_content;
mod color_lut;
mod ies;

pub use color_lut::{ColorLut, builtin_lut};
pub use ies::{IesProfile, builtin_cookie, builtin_ies};

use std::path::Path;

use anyhow::{Context, Result, bail};
use asterune_core_types::assets::{
    self as project_assets, AssetKind, AssetPath, MAX_DECODE_PIXELS, MAX_MATERIALS, MaterialAsset,
};
use asterune_core_types::materials::encode::{self, ProjectMaps, Rgba};
use asterune_core_types::materials::pack::MaterialPack;
use asterune_core_types::materials::{
    MapKind, MaterialAttribution, MaterialDefinition, MaterialManifest,
};
use rayon::prelude::*;

pub fn decode_image(bytes: &[u8]) -> Result<image::DynamicImage> {
    if asterune_texture::is_dds(bytes) {
        let dds =
            asterune_texture::Dds::parse(bytes).map_err(|error| anyhow::anyhow!("{error}"))?;
        let (width, height) = (dds.width, dds.height);
        checked_image_dimensions(width, height)?;
        let pixels = dds
            .decode(0)
            .with_context(|| format!("{:?} DDS pictures cannot be decoded here", dds.format))?;
        let image =
            image::RgbaImage::from_raw(width, height, pixels).context("the DDS is short")?;
        return Ok(image::DynamicImage::ImageRgba8(image));
    }
    if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
        let image = decode_environment(bytes)?;
        return Ok(image::DynamicImage::ImageRgba8(image.to_rgba8()));
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .context("the image could not be read")?;
    match reader.format() {
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP) => {}
        Some(other) => bail!("{other:?} images are not supported; use PNG, JPEG or WebP"),
        None => bail!("that is not an image this engine can read"),
    }
    let (width, height) = reader
        .into_dimensions()
        .context("the image's header could not be read")?;
    if width == 0 || height == 0 {
        bail!("the image is empty");
    }
    if u64::from(width) * u64::from(height) > MAX_DECODE_PIXELS {
        bail!("the image is {width}x{height}, larger than anything the engine will decode");
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .context("the image could not be read")?;
    reader.limits(bounded_image_limits());
    reader.decode().context("the image could not be decoded")
}

pub fn probe_light_profile(bytes: &[u8]) -> Result<(usize, usize)> {
    let profile = IesProfile::parse(&String::from_utf8_lossy(bytes))?;
    Ok((profile.vertical.len(), profile.horizontal.len()))
}

pub fn probe_color_grade(bytes: &[u8]) -> Result<u32> {
    Ok(ColorLut::decode(bytes)?.size)
}

pub fn probe_image(file: &Path) -> Result<(u32, u32)> {
    let bytes = project_assets::read_limited(file, AssetKind::Image.max_bytes())?;
    probe_image_bytes(&bytes)
}

pub fn probe_image_bytes(bytes: &[u8]) -> Result<(u32, u32)> {
    if asterune_texture::is_dds(bytes) {
        let dds = asterune_texture::Dds::parse(bytes)?;
        return checked_image_dimensions(dds.width, dds.height);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .context("the image could not be read")?;
    match reader.format() {
        Some(
            image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Hdr,
        ) => {}
        Some(other) => bail!("{other:?} images are not supported; use PNG, JPEG or WebP"),
        None => bail!("that is not an image this engine can read"),
    }
    let (width, height) = reader
        .into_dimensions()
        .context("the image's header could not be read")?;
    checked_image_dimensions(width, height)
}

fn checked_image_dimensions(width: u32, height: u32) -> Result<(u32, u32)> {
    if width == 0 || height == 0 {
        bail!("the image is empty");
    }
    if width > 16384 || height > 16384 || u64::from(width) * u64::from(height) > MAX_DECODE_PIXELS {
        bail!("the image is {width}x{height}, larger than anything the engine will decode");
    }
    Ok((width, height))
}

pub fn decode_environment(bytes: &[u8]) -> Result<image::DynamicImage> {
    probe_image_bytes(bytes)?;
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Hdr);
    reader.limits(bounded_image_limits());
    reader
        .decode()
        .context("the HDR image could not be decoded")
}

pub fn bounded_image_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(MAX_DECODE_PIXELS * 4 + 64 * 1024 * 1024);
    limits
}

fn layer(image: &image::DynamicImage) -> Rgba {
    let size = encode::LAYER_SIZE;
    let resized = image
        .resize_exact(size, size, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Rgba::new(size, size, resized.into_raw()).expect("resized to the layer size")
}

pub fn compile_material(root: &Path, path: &AssetPath) -> Result<MaterialPack> {
    if path.kind() != AssetKind::Material {
        bail!("{path} is not a material");
    }
    let directory = project_assets::resolve(root, path)?;
    compile_located(&project_assets::Located::File(directory), path)
}

pub fn compile_located(
    directory: &project_assets::Located,
    path: &AssetPath,
) -> Result<MaterialPack> {
    let asset = MaterialAsset::read_located(directory)?;
    for key in &asset.unknown {
        tracing::warn!("Material {path}: {key}");
    }
    let read_map = |file: &str| -> Result<Rgba> {
        let bytes = directory
            .child(file)?
            .read(AssetKind::Material.max_bytes())?;
        let image = decode_image(&bytes).with_context(|| format!("{path}: {file}"))?;
        Ok(layer(&image))
    };
    let optional = |file: &Option<String>| file.as_deref().map(read_map).transpose();
    let maps = ProjectMaps {
        color: Some(read_map(&asset.maps.color)?),
        normal: optional(&asset.maps.normal)?,
        roughness: optional(&asset.maps.roughness)?,
        metalness: optional(&asset.maps.metalness)?,
        occlusion: optional(&asset.maps.occlusion)?,
        height: optional(&asset.maps.height)?,
    };
    Ok(encode::compile_project_material(
        &path.content_id(),
        path.name(),
        &asset.base,
        asset.tuning,
        &maps,
    )?)
}

const LEFT_BARE: &str = "so its variants are drawn as their base material";

fn shipped_material_packs(shipped: &project_assets::ShippedAssets) -> Vec<MaterialPack> {
    static PACKS: std::sync::Mutex<Option<(String, Vec<MaterialPack>)>> =
        std::sync::Mutex::new(None);
    let id = shipped.volume.archive_id();
    let mut held = PACKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((known, packs)) = held.as_ref()
        && *known == id
    {
        return packs.clone();
    }
    let packs: Vec<MaterialPack> = shipped
        .materials()
        .into_iter()
        .take(MAX_MATERIALS)
        .collect::<Vec<_>>()
        .par_iter()
        .filter_map(|path| {
            let directory = shipped.locate(path).ok()?;
            let cooked = directory
                .child(project_assets::COOKED_MATERIAL_FILE)
                .and_then(|file| file.read(AssetKind::Material.max_bytes()));
            let pack = match cooked {
                Ok(bytes) => MaterialPack::parse(&bytes).map_err(anyhow::Error::from),
                Err(_) => compile_located(&directory, path),
            };
            match pack {
                Ok(pack) => Some(pack),
                Err(error) => {
                    tracing::warn!("Skipped material {path}, {LEFT_BARE}: {error:#}");
                    None
                }
            }
        })
        .collect();
    *held = Some((id, packs.clone()));
    packs
}

fn project_materials() -> Option<(std::path::PathBuf, Vec<AssetPath>)> {
    let root = project_assets::project_root()?;
    let library = project_assets::scan(&root);
    let materials: Vec<AssetPath> = library
        .of_kind(AssetKind::Material)
        .map(|found| found.path.clone())
        .collect();
    if materials.len() > MAX_MATERIALS {
        tracing::warn!(
            "Project has {} materials; loading only the first {MAX_MATERIALS}",
            materials.len()
        );
    }
    Some((root, materials.into_iter().take(MAX_MATERIALS).collect()))
}

#[derive(Clone, PartialEq, Eq)]
struct Signature {
    files: Vec<(String, String)>,
}

fn signature(directory: &Path) -> Signature {
    let mut files: Vec<(String, String)> = asterune_platform::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let metadata = asterune_platform::fs::symlink_metadata(entry.path()).ok()?;
                    if !metadata.is_file() {
                        return None;
                    }
                    let hash = project_assets::read_limited(
                        &entry.path(),
                        AssetKind::Material.max_bytes(),
                    )
                    .map(|bytes| project_assets::sha256_hex(&bytes))
                    .unwrap_or_else(|_| format!("unreadable:{}", metadata.len()));
                    Some((entry.file_name().to_string_lossy().into_owned(), hash))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    Signature { files }
}

fn compiled() -> &'static std::sync::Mutex<
    std::collections::HashMap<std::path::PathBuf, (Signature, MaterialPack)>,
> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, (Signature, MaterialPack)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub fn material_packs() -> Vec<MaterialPack> {
    if let Some(shipped) = project_assets::shipped() {
        return shipped_material_packs(&shipped);
    }
    let Some((root, materials)) = project_materials() else {
        return Vec::new();
    };
    if let Ok(mut cache) = compiled().lock() {
        cache.retain(|directory, _| directory.starts_with(&root));
    }
    materials
        .par_iter()
        .filter_map(|path| {
            let directory = path.join(&root);
            let current = signature(&directory);
            if let Ok(cache) = compiled().lock()
                && let Some((held, pack)) = cache.get(&directory)
                && *held == current
            {
                return Some(pack.clone());
            }
            match compile_material(&root, path) {
                Ok(pack) => {
                    if let Ok(mut cache) = compiled().lock() {
                        cache.insert(directory, (current, pack.clone()));
                    }
                    Some(pack)
                }
                Err(error) => {
                    tracing::warn!("Skipped material {path}, {LEFT_BARE}: {error:#}");
                    None
                }
            }
        })
        .collect()
}

pub fn material_manifests() -> Vec<MaterialManifest> {
    let (root, materials) = match project_assets::shipped() {
        Some(shipped) => (None, shipped.materials()),
        None => match project_materials() {
            Some((root, materials)) => (Some(root), materials),
            None => return Vec::new(),
        },
    };
    materials
        .iter()
        .take(MAX_MATERIALS)
        .filter_map(|path| {
            let directory = match &root {
                Some(root) => {
                    project_assets::Located::File(project_assets::resolve(root, path).ok()?)
                }
                None => project_assets::locate(path).ok()?,
            };
            let asset = MaterialAsset::read_located(&directory).ok()?;
            let mut definition = MaterialDefinition::new(asset.base.clone());
            definition.maps.push(MapKind::Color);
            if asset.maps.normal.is_some() {
                definition.maps.push(MapKind::Normal);
            }
            Some(MaterialManifest {
                id: path.content_id(),
                name: path.name().to_owned(),
                description: String::new(),
                attribution: MaterialAttribution {
                    author: "This project".to_owned(),
                    license: "Project".to_owned(),
                    ..Default::default()
                },
                layer_size: encode::LAYER_SIZE,
                mip_levels: encode::MIP_LEVELS,
                format: Default::default(),
                materials: vec![definition],
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn png_dimensions_preserved() {
        let decoded = decode_image(&png(3, 2)).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (3, 2));
    }

    #[test]
    fn oversized_image_header_rejected() {
        let mut bytes = png(1, 1);
        bytes[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        bytes[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        let error = decode_image(&bytes).unwrap_err().to_string();
        assert!(
            error.contains("larger") || error.contains("read"),
            "{error}"
        );
    }

    #[test]
    fn non_image_rejected() {
        assert!(decode_image(b"#!/bin/sh\nrm -rf /\n").is_err());
        assert!(decode_image(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err());
        assert!(decode_image(&[]).is_err());
    }

    #[test]
    fn hdr_is_probed_and_decoded_with_bounds_and_linear_light() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::Rgb32FImage::from_pixel(8, 4, image::Rgb([2.0, 0.5, 0.25]))
            .write_to(&mut bytes, image::ImageFormat::Hdr)
            .unwrap();
        let bytes = bytes.into_inner();
        assert_eq!(probe_image_bytes(&bytes).unwrap(), (8, 4));
        let linear = decode_environment(&bytes).unwrap().to_rgb32f();
        assert!(linear.get_pixel(0, 0)[0] > 1.9);
        let oversized = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 100000\n";
        assert!(decode_environment(oversized).is_err());
        assert!(probe_image_bytes(oversized).is_err());
    }

    #[test]
    fn material_directory_compiles_to_pack() {
        let root = asterune_testkit::scratch_path("engine-material");
        let directory = root.join("materials/walls/Mossy");
        asterune_platform::fs::create_dir_all(&directory).unwrap();
        asterune_platform::fs::write(directory.join("color.png"), png(64, 64)).unwrap();
        asterune_platform::fs::write(directory.join("rough.png"), png(32, 32)).unwrap();
        MaterialAsset {
            format: 1,
            base: "Brick".into(),
            maps: project_assets::MaterialMaps {
                color: "color.png".into(),
                roughness: Some("rough.png".into()),
                ..Default::default()
            },
            tuning: Default::default(),
            unknown: Vec::new(),
        }
        .write(&directory)
        .unwrap();

        let path = AssetPath::parse("asset://materials/walls/Mossy").unwrap();
        let pack = compile_material(&root, &path).unwrap();
        assert_eq!(pack.manifest.id, "asset://materials/walls/Mossy");
        assert_eq!(
            pack.manifest.materials[0].maps,
            vec![MapKind::Color, MapKind::Surface]
        );

        let before = signature(&directory);
        let file = directory.join(project_assets::MATERIAL_FILE);
        let json = asterune_platform::fs::read_to_string(&file).unwrap();
        let tuned = json.replace("\"normalStrength\": 1.0", "\"normalStrength\": 0.5");
        assert_eq!(tuned.len(), json.len(), "the same size, on purpose");
        assert_ne!(tuned, json);
        asterune_platform::fs::write(&file, &tuned).unwrap();
        assert!(
            signature(&directory) != before,
            "a retune is a material the cache has not compiled"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
