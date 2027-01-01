pub mod bridge;
pub mod dependency;
pub mod environment;
pub mod fbx;
pub mod gltf;
pub mod obj;
pub mod plan;
pub mod ply;
pub mod polygons;
pub mod scene;
pub mod sidecar;
pub mod skin;
pub mod stl;
pub mod texture;

#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context, Result, bail};
pub use plan::{
    Grouping, ImportOptions, ImportPlan, ImportReport, MAX_MORPHS, MAX_SKIN_BONES, PlanBone,
    PlanCamera, PlanClip, PlanEnvironment, PlanLight, PlanLightKind, PlanMorph, PlanNode, PlanPart,
    PlanSkeleton, PlanSkin, PlanSun, PlanTrack, Polygons,
};
pub use scene::{
    ChannelPath, ImportedAnimation, ImportedCamera, ImportedChannel, ImportedEnvironment,
    ImportedLight, ImportedScene, ImportedSkin, Interpolation, LightKind, SourceFormat, UpAxis,
};

#[derive(Clone, Debug)]
pub struct Capabilities {
    pub native: Vec<SourceFormat>,
    pub bridged: Vec<SourceFormat>,
    pub blender: Option<bridge::Blender>,
}

impl Capabilities {
    pub fn available(&self) -> Vec<SourceFormat> {
        let mut formats = self.native.clone();
        if self.blender.is_some() {
            formats.extend(self.bridged.iter().copied());
        }
        formats
    }

    pub fn extensions(&self) -> Vec<&'static str> {
        self.available()
            .into_iter()
            .flat_map(|format| format.extensions().iter().copied())
            .collect()
    }

    pub fn accepts(&self, path: &Path) -> bool {
        detect(path).is_some_and(|format| self.available().contains(&format))
    }
}

pub fn capabilities() -> Capabilities {
    let (bridged, native): (Vec<SourceFormat>, Vec<SourceFormat>) = SourceFormat::ALL
        .iter()
        .copied()
        .partition(|format| format.needs_blender());
    Capabilities {
        native,
        bridged,
        blender: bridge::find(),
    }
}

pub fn detect(path: &Path) -> Option<SourceFormat> {
    let extension = path.extension()?.to_str()?;
    SourceFormat::from_extension(extension)
}

pub fn import_path(path: &Path, options: &ImportOptions) -> Result<ImportPlan> {
    let scene = read_path(path)?;
    plan::plan(&scene, options)
}

pub fn read_path(path: &Path) -> Result<ImportedScene> {
    let source = resolve_source(path)?;
    let mut scene = read_source(&source)?;
    sidecar::apply(&mut scene, &source);
    if asterune_platform::fs::is_dir(path) {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        for extension in ["gltf", "glb"] {
            let collision = path.join(format!("{stem}_Collision.{extension}"));
            if asterune_platform::fs::is_file(&collision) {
                scene.collision = Some(Box::new(read_source(&collision)?));
                break;
            }
        }
    }
    Ok(scene)
}

fn read_source(path: &Path) -> Result<ImportedScene> {
    let Some(format) = detect(path) else {
        bail!(
            "{} is not a supported model format; expected {}",
            path.display(),
            readable_list()
        );
    };
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Model")
        .to_owned();

    if format.needs_blender() {
        let Some(blender) = bridge::find() else {
            bail!(
                "reading {} requires Blender. Install Blender, set {}, or export as glTF (.glb).",
                format.label(),
                asterune_env::BLENDER.name()
            );
        };
        let bytes = bridge::convert(&blender, path, format)?;
        let mut scene = gltf::read(&bytes, None, &name)?;
        scene.format = format;
        scene.warn(format!("converted by {}", blender.version));
        return Ok(scene);
    }

    let bytes = read_model_file(path)?;
    let base = path.parent();
    read_bytes(&bytes, format, base, &name)
}

pub fn resolve_source(path: &Path) -> Result<std::path::PathBuf> {
    if !asterune_platform::fs::is_dir(path) {
        return Ok(path.to_owned());
    }
    let mut sources = std::collections::BTreeMap::<String, Vec<std::path::PathBuf>>::new();
    for entry in asterune_platform::fs::read_dir(path)? {
        let file = entry?.path();
        if !asterune_platform::fs::is_file(&file) || detect(&file).is_none() {
            continue;
        }
        let stem = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if stem.to_ascii_lowercase().ends_with("_collision") {
            continue;
        }
        sources.entry(stem).or_default().push(file);
    }
    if sources.len() != 1 {
        bail!(
            "{} contains {} model groups; select a model file to import",
            path.display(),
            sources.len()
        );
    }
    let mut files = sources.into_values().next().unwrap();
    files.sort_by_key(|file| match detect(file) {
        Some(SourceFormat::Gltf) => 0,
        Some(SourceFormat::Glb) => 1,
        Some(SourceFormat::Fbx) => 2,
        Some(SourceFormat::Obj) => 3,
        Some(SourceFormat::Blend) => 4,
        _ => 5,
    });
    Ok(files.remove(0))
}

pub const MAX_MODEL_FILE_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) fn read_model_file(path: &Path) -> Result<Vec<u8>> {
    let length = asterune_platform::fs::metadata(path)
        .with_context(|| format!("{} could not be read", path.display()))?
        .len();
    if length > MAX_MODEL_FILE_BYTES {
        bail!(
            "{} is {length} bytes, over the {MAX_MODEL_FILE_BYTES}-byte limit for a model file",
            path.display()
        );
    }
    asterune_platform::fs::read(path)
        .with_context(|| format!("{} could not be read", path.display()))
}

pub fn read_bytes(
    bytes: &[u8],
    format: SourceFormat,
    base: Option<&Path>,
    name: &str,
) -> Result<ImportedScene> {
    match format {
        SourceFormat::Gltf | SourceFormat::Glb => gltf::read(bytes, base, name),
        SourceFormat::Obj => {
            let text =
                std::str::from_utf8(bytes).context("this OBJ is not text; OBJ is a text format")?;
            obj::read(text, base, name)
        }
        SourceFormat::Fbx => fbx::read(bytes, base, name),
        SourceFormat::Stl => stl::read(bytes, name),
        SourceFormat::Ply => ply::read(bytes, name),
        other => bail!(
            "{} has to go through Blender; read it with `read_path` so the bridge can run",
            other.label()
        ),
    }
}

pub fn read_unknown(bytes: &[u8], base: Option<&Path>, name: &str) -> Result<ImportedScene> {
    let format = sniff(bytes).ok_or_else(|| {
        anyhow::anyhow!("these bytes are not a model in any format this build reads")
    })?;
    read_bytes(bytes, format, base, name)
}

pub fn sniff(bytes: &[u8]) -> Option<SourceFormat> {
    if gltf::is_glb(bytes) {
        return Some(SourceFormat::Glb);
    }
    if fbx::is_fbx(bytes) {
        return Some(SourceFormat::Fbx);
    }
    if bytes.starts_with(b"ply") {
        return Some(SourceFormat::Ply);
    }
    if stl::is_binary(bytes) {
        return Some(SourceFormat::Stl);
    }
    let head = &bytes[..bytes.len().min(4096)];
    let text = std::str::from_utf8(head).ok()?;
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))?;
    if first.starts_with("solid") {
        return Some(SourceFormat::Stl);
    }
    if first.starts_with('{') && text.contains("\"asset\"") {
        return Some(SourceFormat::Gltf);
    }
    let keyword = first.split_whitespace().next()?;
    matches!(
        keyword,
        "v" | "vn" | "vt" | "o" | "g" | "f" | "mtllib" | "usemtl"
    )
    .then_some(SourceFormat::Obj)
}

fn readable_list() -> String {
    let names: Vec<String> = SourceFormat::ALL
        .iter()
        .flat_map(|format| format.extensions().iter().map(|value| format!(".{value}")))
        .collect();
    names.join(", ")
}
