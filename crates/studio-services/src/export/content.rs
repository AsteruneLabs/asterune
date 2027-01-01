use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_core_types::assets;
use asterune_core_types::assets::AssetKind;
use asterune_fs::tree::{Kind, Walk};
use asterune_game_core::instance::InstanceArena;

use super::profiles::Cooking;
use super::sha256_hex;
use crate::i18n::tr;
use crate::library;

pub const ICON_FILE: &str = "icon.png";
pub const ICNS_FILE: &str = "icon.icns";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Partition {
    #[default]
    Client,
    Server,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetPlan {
    pub cooking: Cooking,
    pub partition: Partition,
    pub included: Vec<String>,
    pub unusable: usize,
    pub excluded: Vec<String>,
    pub count: usize,
    pub sha256: String,
}

pub fn plan(
    root: &Path,
    cooking: Cooking,
    places: &[(String, InstanceArena)],
) -> Result<AssetPlan> {
    plan_for(root, cooking, places, Partition::Client)
}

pub fn a_server_can_use(kind: AssetKind) -> bool {
    match kind {
        AssetKind::Video => true,
        AssetKind::BakedLighting => true,
        AssetKind::Image
        | AssetKind::TextureGraph
        | AssetKind::Bake
        | AssetKind::Audio
        | AssetKind::Material
        | AssetKind::LightProfile
        | AssetKind::ColorGrade
        | AssetKind::VolumeTexture
        | AssetKind::Font => false,
    }
}

fn graph_inputs(text: &str) -> Vec<String> {
    fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) if text.starts_with(assets::SCHEME) => {
                out.push(text.clone())
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, out)),
            serde_json::Value::Object(fields) => fields.values().for_each(|item| walk(item, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        walk(&value, &mut out);
    }
    out
}

pub fn plan_for(
    root: &Path,
    cooking: Cooking,
    places: &[(String, InstanceArena)],
    partition: Partition,
) -> Result<AssetPlan> {
    let listing = library::list(root);
    let wanted: Option<BTreeSet<String>> = match cooking {
        Cooking::All => None,
        Cooking::Used => {
            let mut referenced = Vec::new();
            let mut in_scripts = Vec::new();
            for (_, arena) in places {
                referenced.extend(
                    library::references(arena)
                        .into_iter()
                        .map(|(_, _, value)| value),
                );
                in_scripts.extend(
                    library::script_references(arena)
                        .into_iter()
                        .map(|(_, reference)| reference),
                );
            }
            let named = |referenced: &[String], content_id: &str| {
                referenced
                    .iter()
                    .any(|reference| assets::names_entry(reference, content_id))
                    || in_scripts.iter().any(|said| said.could_name(content_id))
            };
            for asset in &listing.assets {
                if asset.kind == AssetKind::TextureGraph
                    && named(&referenced, &asset.content_id)
                    && let Ok(path) = assets::AssetPath::parse(&asset.content_id)
                    && let Ok(text) = asterune_platform::fs::read_to_string(path.join(root))
                {
                    referenced.extend(graph_inputs(&text));
                }
            }
            Some(
                listing
                    .assets
                    .iter()
                    .filter(|asset| named(&referenced, &asset.content_id))
                    .map(|asset| asset.content_id.clone())
                    .collect(),
            )
        }
    };

    let mut included = Vec::new();
    let mut excluded = Vec::new();
    let mut unusable_count = 0;
    for asset in &listing.assets {
        let unreferenced = wanted
            .as_ref()
            .is_some_and(|wanted| !wanted.contains(&asset.content_id));
        let unusable = partition == Partition::Server && !a_server_can_use(asset.kind);
        let authoring = asset.kind == AssetKind::Bake;
        if unreferenced || unusable || authoring {
            if unusable {
                unusable_count += 1;
            }
            excluded.push(asset.content_id.clone());
        } else {
            included.push(asset.path.clone());
        }
    }
    included.sort();
    excluded.sort();

    let listed = cooking == Cooking::Used || partition == Partition::Server;

    let files = if !listed {
        files_under(root, root)?
    } else {
        {
            let mut files = Vec::new();
            for relative in &included {
                let at = root.join(relative);
                if asterune_platform::fs::is_dir(&at) {
                    files.extend(files_under(root, &at)?);
                } else if asterune_platform::fs::is_file(&at) {
                    files.push(relative_slashed(root, &at));
                }
            }
            files
        }
    };
    let count = if listed {
        included.len()
    } else {
        listing.assets.len()
    };
    Ok(AssetPlan {
        cooking,
        partition,
        unusable: unusable_count,
        included: if listed { included } else { Vec::new() },
        excluded,
        count,
        sha256: digest(root, &files)?,
    })
}

pub fn plan_of_nothing() -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"asterune-assets-1");
    hex::encode(hasher.finalize())
}

fn digest(root: &Path, files: &[String]) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut sorted: Vec<&String> = files.iter().collect();
    sorted.sort();
    sorted.dedup();
    let mut hasher = Sha256::new();
    hasher.update(b"asterune-assets-1");
    for relative in sorted {
        let path = relative
            .split('/')
            .fold(root.to_path_buf(), |at, part| at.join(part));
        let bytes = asterune_platform::fs::read(&path).with_context(|| {
            tr!(
                "export.errors.failed_read_path",
                path = path.display().to_string()
            )
        })?;
        hasher.update((relative.len() as u64).to_le_bytes());
        hasher.update(relative.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn files_in(root: &Path, at: &Path) -> Result<Vec<String>> {
    files_under(root, at)
}

fn files_under(root: &Path, at: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in Walk::new(at) {
        let entry = entry.map_err(|error| {
            let message = tr!(
                "export.errors.failed_read",
                at = error.path().display().to_string()
            );
            anyhow::Error::new(error).context(message)
        })?;
        let path = entry.path();
        if entry.kind() == Kind::Symlink {
            bail!(
                "{}",
                tr!(
                    "export.errors.cannot_export_symlink_path",
                    path = path.display().to_string()
                )
            );
        } else if entry.kind() == Kind::File {
            files.push(relative_slashed(root, path));
        }
    }
    Ok(files)
}

fn relative_slashed(root: &Path, path: &Path) -> String {
    super::report::relative_slashed(root, path)
}

impl AssetPlan {
    pub fn ships_nothing(&self) -> bool {
        self.count == 0 && (self.cooking == Cooking::Used || self.partition == Partition::Server)
    }
}

pub fn copy(root: &Path, destination: &Path, plan: &AssetPlan) -> Result<()> {
    match plan.cooking {
        Cooking::All if plan.partition == Partition::Client => super::copy_dir(root, destination),
        _ => {
            asterune_platform::fs::create_dir_all(destination)?;
            for relative in &plan.included {
                let from = relative
                    .split('/')
                    .fold(root.to_path_buf(), |at, part| at.join(part));
                let to = relative
                    .split('/')
                    .fold(destination.to_path_buf(), |at, part| at.join(part));
                if let Some(parent) = to.parent() {
                    asterune_platform::fs::create_dir_all(parent)?;
                }
                if asterune_platform::fs::is_dir(&from) {
                    super::copy_dir(&from, &to)?;
                } else if asterune_platform::fs::is_file(&from) {
                    asterune_platform::fs::copy(&from, &to).with_context(|| {
                        tr!(
                            "export.errors.failed_copy",
                            from = from.display().to_string()
                        )
                    })?;
                }
            }
            Ok(())
        }
    }
}

pub fn icon_path(project_root: &Path, named: Option<&str>) -> Option<PathBuf> {
    let named = named?.trim();
    if named.is_empty() {
        return None;
    }
    let path = PathBuf::from(named);
    Some(if path.is_absolute() {
        path
    } else {
        project_root.join(path)
    })
}

pub struct Icon {
    pub png: Vec<u8>,
    image: image::RgbaImage,
    icns: std::sync::OnceLock<Vec<u8>>,
}

impl Icon {
    pub fn read(path: &Path) -> Result<Self> {
        let png = asterune_platform::fs::read(path).with_context(|| {
            tr!(
                "export.errors.failed_read_icon_path",
                path = path.display().to_string()
            )
        })?;
        let image = image::load_from_memory(&png)
            .with_context(|| {
                tr!(
                    "export.messages.unsupported_image_file_path",
                    path = path.display().to_string()
                )
            })?
            .into_rgba8();
        if image.width() == 0 || image.height() == 0 {
            bail!(
                "{}",
                tr!(
                    "export.messages.no_pixel_data_path",
                    path = path.display().to_string()
                )
            );
        }
        Ok(Self {
            png,
            image,
            icns: std::sync::OnceLock::new(),
        })
    }

    pub fn is_square(&self) -> bool {
        self.image.width() == self.image.height()
    }

    pub fn edge(&self) -> u32 {
        self.image.width().min(self.image.height())
    }

    pub fn to_icns(&self) -> Result<Vec<u8>> {
        if let Some(made) = self.icns.get() {
            return Ok(made.clone());
        }
        let made = self.make_icns()?;
        Ok(self.icns.get_or_init(|| made).clone())
    }

    fn make_icns(&self) -> Result<Vec<u8>> {
        const SIZES: [(&[u8; 4], u32); 7] = [
            (b"icp4", 16),
            (b"icp5", 32),
            (b"icp6", 64),
            (b"ic07", 128),
            (b"ic08", 256),
            (b"ic09", 512),
            (b"ic10", 1024),
        ];
        let mut body = Vec::new();
        for (kind, edge) in SIZES {
            let png = self.png_at(edge)?;
            body.extend_from_slice(kind);
            body.extend_from_slice(&((png.len() + 8) as u32).to_be_bytes());
            body.extend_from_slice(&png);
        }
        let mut icns = Vec::with_capacity(body.len() + 8);
        icns.extend_from_slice(b"icns");
        icns.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
        icns.extend_from_slice(&body);
        Ok(icns)
    }

    fn png_at(&self, edge: u32) -> Result<Vec<u8>> {
        let scaled = image::imageops::resize(
            &self.image,
            edge,
            edge,
            image::imageops::FilterType::Lanczos3,
        );
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(scaled)
            .write_to(&mut out, image::ImageFormat::Png)
            .with_context(|| tr!("export.errors.failed_encode_icon"))?;
        Ok(out.into_inner())
    }

    pub fn sha256(&self) -> String {
        sha256_hex(&self.png)
    }

    pub fn square_picture(&self) -> image::DynamicImage {
        let edge = self.image.width().max(self.image.height()).min(256);
        let scale = edge as f32 / self.image.width().max(self.image.height()) as f32;
        let width = ((self.image.width() as f32 * scale).round() as u32).clamp(1, edge);
        let height = ((self.image.height() as f32 * scale).round() as u32).clamp(1, edge);
        let scaled = image::imageops::resize(
            &self.image,
            width,
            height,
            image::imageops::FilterType::Lanczos3,
        );
        let mut square = image::RgbaImage::new(edge, edge);
        image::imageops::overlay(
            &mut square,
            &scaled,
            i64::from((edge - width) / 2),
            i64::from((edge - height) / 2),
        );
        image::DynamicImage::ImageRgba8(square)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square_png(edge: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(edge, edge, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("export-content-{tag}"))
    }

    #[test]
    fn physical_file_digest_keeps_subtree_paths_and_hidden_files() {
        let root = scratch("physical-digest");
        asterune_platform::fs::create_dir_all(root.join("material/empty")).unwrap();
        asterune_platform::fs::write(root.join("material/a.png"), b"image").unwrap();
        asterune_platform::fs::write(root.join("material/.metadata"), b"hidden").unwrap();
        asterune_platform::fs::write(root.join("outside.png"), b"outside").unwrap();
        let mut files = files_under(&root, &root.join("material")).unwrap();
        files.sort();
        assert_eq!(files, ["material/.metadata", "material/a.png"]);
        assert_eq!(
            digest(&root, &files).unwrap(),
            "458364abe8c84602265091b38a1739581277dc84978ac030b4d4e09e2a9f302d"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn file_collection_rejects_nested_links_and_linked_root() {
        let root = scratch("physical-links");
        let material = root.join("material");
        asterune_platform::fs::create_dir(&material).unwrap();
        std::os::unix::fs::symlink(&material, material.join("cycle")).unwrap();
        assert!(files_under(&root, &material).is_err());
        let linked = root.join("linked");
        std::os::unix::fs::symlink(&material, &linked).unwrap();
        assert!(files_under(&root, &linked).is_err());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn icns_contains_required_sizes() {
        let root = scratch("icns");
        let path = root.join("icon.png");
        asterune_platform::fs::write(&path, square_png(512)).unwrap();
        let icon = Icon::read(&path).unwrap();
        assert!(icon.is_square());
        assert_eq!(icon.edge(), 512);

        let icns = icon.to_icns().unwrap();
        assert_eq!(&icns[0..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
            icns.len()
        );

        let mut at = 8;
        let mut seen = Vec::new();
        while at < icns.len() {
            let kind = String::from_utf8(icns[at..at + 4].to_vec()).unwrap();
            let length = u32::from_be_bytes(icns[at + 4..at + 8].try_into().unwrap()) as usize;
            let payload = &icns[at + 8..at + length];
            assert_eq!(&payload[1..4], b"PNG", "{kind} is not a PNG");
            let decoded = image::load_from_memory(payload).unwrap();
            let expected = match kind.as_str() {
                "icp4" => 16,
                "icp5" => 32,
                "icp6" => 64,
                "ic07" => 128,
                "ic08" => 256,
                "ic09" => 512,
                "ic10" => 1024,
                other => panic!("unexpected record {other}"),
            };
            assert_eq!(decoded.width(), expected, "{kind}");
            assert_eq!(decoded.height(), expected, "{kind}");
            seen.push(kind);
            at += length;
        }
        assert_eq!(seen.len(), 7);

        let oblong = root.join("wide.png");
        let image = image::RgbaImage::from_pixel(64, 32, image::Rgba([1, 2, 3, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        asterune_platform::fs::write(&oblong, out.into_inner()).unwrap();
        assert!(!Icon::read(&oblong).unwrap().is_square());

        assert!(Icon::read(&root.join("nothing.png")).is_err());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asset_digest_is_order_independent() {
        let root = scratch("digest");
        asterune_platform::fs::create_dir_all(root.join("images")).unwrap();
        asterune_platform::fs::write(root.join("images").join("a.png"), b"one").unwrap();
        asterune_platform::fs::write(root.join("images").join("b.png"), b"two").unwrap();
        let first = digest(&root, &["images/b.png".into(), "images/a.png".into()]).unwrap();
        let second = digest(&root, &["images/a.png".into(), "images/b.png".into()]).unwrap();
        assert_eq!(first, second);
        asterune_platform::fs::write(root.join("images").join("b.png"), b"three").unwrap();
        assert_ne!(
            first,
            digest(&root, &["images/a.png".into(), "images/b.png".into()]).unwrap()
        );
        assert_ne!(
            digest(&root, &["images/a.png".into()]).unwrap(),
            digest(&root, &["images/b.png".into()]).unwrap()
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
