use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;

use asterune_bake::{
    Bake, BakeMesh, Job, MapKind, MaterialMap, MaterialSource, Output, Script, SourceMaps, Stamp,
};
use asterune_game_core::HostFailure;
use asterune_game_core::assets::{self, AssetKind, AssetPath};
use asterune_game_core::instance::object::GeometrySource;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId, paths};
use asterune_luau_contract::{AstraType, Domain, operation};
use asterune_studio_services::tasks::{Commit, TaskContext, TaskError};
use asterune_texture_graph::Unmade;
use glam::Mat4;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::StudioHost;
use super::file_steps::{FileStep, FileSteps, write_file};
use crate::StudioDocument;

const FOLDER: &str = "Bakes";

#[derive(Default)]
pub(super) struct BakeState {
    history: FileSteps,
    running: RefCell<HashMap<String, u64>>,
    /// Moves on whenever a bake is made, changed or run.
    revision: Cell<u64>,
    stamps: RefCell<(u64, u64, HashMap<u64, Result<Stamped, String>>)>,
}

#[derive(Clone, Default)]
struct Stamped {
    stamp: Stamp,
    files: Vec<PathBuf>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BakeOutput {
    pub map: String,
    /// Content ID.
    pub file: String,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BakeView {
    /// Bake asset ID, such as `asset://Bakes/Rock.bake`.
    pub path: String,
    pub name: String,
    /// maps or material.
    pub kind: String,
    pub low: Option<String>,
    pub high: Option<String>,
    pub target: Option<String>,
    /// The maps it makes, and every map it could.
    pub maps: Vec<String>,
    pub choices: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub padding: u32,
    pub distance: Option<f32>,
    pub samples: Option<u32>,
    pub occlusion_distance: Option<f32>,
    /// Applies the baked maps to the low-resolution target object.
    pub apply: bool,
    /// A material bake: the level of detail it is worn from as a far look
    /// (0: in place of the material).
    pub far_level: Option<u8>,
    pub outputs: Vec<BakeOutput>,
    /// True if the sources have changed or the bake has never run.
    pub stale: bool,
    pub running: bool,
    /// Why it cannot run now (a source is gone).
    pub problem: Option<String>,
}

#[derive(Deserialize, AstraType)]
struct PathRequest {
    path: String,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct NewMapsRequest {
    low: InstanceId,
    high: Option<InstanceId>,
    name: Option<String>,
    run: Option<bool>,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct NewMaterialRequest {
    id: InstanceId,
    name: Option<String>,
    run: Option<bool>,
}

#[derive(Deserialize, AstraType)]
struct SetRequest {
    path: String,
    changes: BakeChanges,
}

/// Partial update. Omitted fields retain their current values.
#[derive(Deserialize, AstraType, Default)]
#[serde(rename_all = "camelCase")]
struct BakeChanges {
    width: Option<u32>,
    height: Option<u32>,
    padding: Option<u32>,
    maps: Option<Vec<String>>,
    distance: Option<f32>,
    samples: Option<u32>,
    occlusion_distance: Option<f32>,
    apply: Option<bool>,
    far_level: Option<u8>,
    /// Instance paths of its sources.
    low: Option<String>,
    high: Option<String>,
    target: Option<String>,
}

#[derive(Deserialize, AstraType, Clone, Copy, PartialEq, Eq)]
enum BakeKind {
    Maps,
    Material,
}

#[derive(Deserialize, AstraType)]
struct FromSelectionRequest {
    kind: BakeKind,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Started {
    pub(super) task: u64,
}

fn refused(message: impl Into<String>) -> HostFailure {
    HostFailure::new("refused", message)
}

fn kind_of(bake: &Bake) -> &'static str {
    match bake.job {
        Job::Maps { .. } => "maps",
        Job::Material { .. } => "material",
    }
}

fn source_geometry(
    document: &StudioDocument,
    id: InstanceId,
) -> Result<
    (
        String,
        &asterune_game_core::instance::object::Geometry,
        Mat4,
    ),
    String,
> {
    let arena = document.arena();
    let name = arena
        .get(id)
        .map_or_else(|| format!("instance {id}"), |node| node.name.clone());
    let object = arena
        .object(id)
        .ok_or_else(|| format!("{name} is not an Object"))?;
    let geometry = object
        .geometry
        .as_ref()
        .ok_or_else(|| format!("{name} has no Geometry"))?;
    let pose = arena
        .world_pose(id)
        .ok_or_else(|| format!("{name} is not in the scene"))?;
    let transform = Mat4::from_rotation_translation(pose.rotation, pose.position);
    Ok((name, geometry, transform))
}

fn stamp_modified(stamp: &mut Stamp, file: &std::path::Path) {
    if let Ok(since) = asterune_platform::fs::metadata(file)
        .and_then(|meta| meta.modified())
        .map(|modified| {
            modified
                .duration_since(asterune_platform::time::UNIX_EPOCH)
                .unwrap_or_default()
        })
    {
        stamp.add(&since.as_nanos().to_le_bytes());
    }
}

fn stamp_text(stamp: &mut Stamp, text: &str) {
    stamp.add(text.as_bytes()).add(&[0]);
}

fn source_stamp(document: &StudioDocument, id: InstanceId) -> Result<Stamped, String> {
    let (_, geometry, transform) = source_geometry(document, id)?;
    let mut stamp = Stamp::default();
    stamp.add_floats(transform.to_cols_array());
    if let GeometrySource::Asset(asset) = &geometry.source {
        stamp.add(asset.asset.trim().as_bytes());
        stamp.add_floats(asset.offset.to_array());
        stamp.add_floats(asset.scale.to_array());
        let file =
            asterune_fs::path::from_file_url(asset.asset.trim()).unwrap_or(asset.asset.trim());
        return Ok(Stamped {
            stamp,
            files: vec![PathBuf::from(file)],
        });
    }
    let mesh = asterune_game_core::instance::geometry::mesh_of(geometry);
    stamp.add_floats(mesh.positions.iter().flat_map(|p| p.to_array()));
    for face in &mesh.faces {
        stamp.add(&face.material.to_le_bytes());
        for corner in &face.corners {
            stamp.add(&corner.vertex.to_le_bytes());
            stamp.add_floats(corner.uv.to_array());
            stamp.add_floats(corner.color.unwrap_or([1.0; 4]));
        }
    }
    Ok(Stamped {
        stamp,
        files: Vec::new(),
    })
}

fn source_mesh(document: &StudioDocument, id: InstanceId) -> Result<(BakeMesh, Mat4), String> {
    let (name, geometry, transform) = source_geometry(document, id)?;
    if let GeometrySource::Asset(asset) = &geometry.source {
        let (vertices, indices) =
            asterune_engine::lightmaps::asset_mesh(asset).ok_or_else(|| {
                format!(
                    "Cannot read the model file for {name}: {}",
                    asset.asset.trim()
                )
            })?;
        let placed =
            transform * Mat4::from_translation(asset.offset) * Mat4::from_scale(asset.scale.abs());
        let normal_matrix = glam::Mat3::from_mat4(placed).inverse().transpose();
        let colored = vertices.iter().any(|vertex| vertex.color != [u16::MAX; 4]);
        let mesh = BakeMesh {
            positions: vertices
                .iter()
                .map(|vertex| placed.transform_point3(glam::Vec3::from(vertex.position)))
                .collect(),
            normals: vertices
                .iter()
                .map(|vertex| {
                    (normal_matrix * glam::Vec3::from(vertex.normal)).normalize_or(glam::Vec3::Y)
                })
                .collect(),
            uvs: vertices
                .iter()
                .map(|vertex| glam::Vec2::from(vertex.uv))
                .collect(),
            ids: vec![0; indices.len() / 3],
            indices,
            colors: if colored {
                vertices
                    .iter()
                    .map(|vertex| vertex.color.map(|channel| f32::from(channel) / 65535.0))
                    .collect()
            } else {
                Vec::new()
            },
        };
        return Ok((mesh, placed));
    }
    let baked = asterune_game_core::instance::geometry::mesh_of(geometry).bake();
    if baked.is_empty() {
        return Err(format!("{name} has no triangles"));
    }
    Ok((BakeMesh::from_baked(&baked, transform), transform))
}

#[derive(Clone, Debug)]
struct PictureRequest {
    asset: String,
    material: u8,
    roughness: Option<f32>,
    metalness: Option<f32>,
    tiling: Option<f32>,
    named_by: String,
}

impl PictureRequest {
    fn load(&self) -> Result<Option<asterune_bake::PictureMaps>, String> {
        let Some(pictures) = asterune_render::render::material_pictures(&self.asset, self.material)
        else {
            if self.asset.is_empty() {
                return Ok(None);
            }
            return Err(format!(
                "{}: no textures found for material {}. Baking without its textures",
                self.named_by, self.asset
            ));
        };
        let texels = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_deref()
                .map(|bytes| bytes.as_chunks::<4>().0.to_vec())
                .unwrap_or_default()
        };
        let params = pictures.params;
        Ok(Some(asterune_bake::PictureMaps {
            size: pictures.size,
            color: texels(&pictures.color)
                .iter()
                .map(|texel| {
                    glam::Vec3::new(
                        asterune_bake::to_linear(f32::from(texel[0]) / 255.0),
                        asterune_bake::to_linear(f32::from(texel[1]) / 255.0),
                        asterune_bake::to_linear(f32::from(texel[2]) / 255.0),
                    )
                })
                .collect(),
            normal: texels(&pictures.normal)
                .iter()
                .map(|texel| {
                    glam::Vec2::new(f32::from(texel[3]), f32::from(texel[1])) / 255.0 * 2.0
                        - glam::Vec2::ONE
                })
                .collect(),
            surface: texels(&pictures.surface)
                .iter()
                .map(|texel| {
                    glam::Vec3::new(
                        f32::from(texel[0]),
                        f32::from(texel[1]),
                        f32::from(texel[2]),
                    ) / 255.0
                })
                .collect(),
            tiling: self.tiling.unwrap_or(params.tiling),
            brightness: params.brightness,
            roughness: params.roughness,
            metallic: params.metallic,
            normal_strength: params.normal_strength,
            color_influence: params.color_influence,
            mean: pictures.mean,
            roughness_override: self.roughness,
            metalness_override: self.metalness,
        }))
    }
}

struct BakeSource {
    material: MaterialSource,
    picture_request: PictureRequest,
    later: Vec<(MapOf, String)>,
}

type MapOf = fn(&mut SourceMaps) -> &mut Option<asterune_texture_graph::Picture>;

fn material_source(
    document: &StudioDocument,
    id: InstanceId,
    read_pictures: bool,
) -> Result<(BakeSource, Vec<String>, Stamped), String> {
    let arena = document.arena();
    let name = arena
        .get(id)
        .map_or_else(|| format!("instance {id}"), |node| node.name.clone());
    let look = arena
        .object(id)
        .and_then(|object| object.renderable.as_ref())
        .ok_or_else(|| format!("{name} has no Renderable component"))?;
    let mut stamp = Stamp::default();
    stamp
        .add_floats(look.color)
        .add_floats([look.transparency])
        .add(&[look.material]);
    stamp_text(&mut stamp, look.material_asset());
    stamp_text(&mut stamp, look.material_variant());
    stamp_text(&mut stamp, look.texture());
    stamp.add_floats(look.vertex_color);
    if let Some(surface) = look.surface.as_deref() {
        stamp.add(&serde_json::to_vec(surface).unwrap_or_default());
    }
    let mut files = Vec::new();
    let mut issues = Vec::new();
    let mut source = MaterialSource {
        color: [look.color[0], look.color[1], look.color[2]],
        transparency: look.transparency,
        ..Default::default()
    };
    let mut picture_request = None;
    let mut maps = SourceMaps::default();
    let mut later = Vec::new();
    let mut load = |map: MapOf, reference: &str| {
        let reference = reference.trim();
        if reference.is_empty() {
            return false;
        }
        stamp.add(reference.as_bytes());
        if let Ok(path) = AssetPath::parse(assets::split_output(reference).0)
            && let Some(root) = assets::project_root()
        {
            files.push(path.join(&root));
        }
        if !read_pictures {
            return false;
        }
        match asterune_texture_graph::load_project_image(reference) {
            Ok(picture) => *map(&mut maps) = Some(picture),
            Err(Unmade::Later) => later.push((map, reference.to_owned())),
            Err(Unmade::Failed(error)) => {
                issues.push(unreadable(reference, &error));
                return false;
            }
        }
        true
    };
    let mut colored = false;
    if let Some(surface) = look.surface.as_deref() {
        source.color = [
            source.color[0] * surface.color[0],
            source.color[1] * surface.color[1],
            source.color[2] * surface.color[2],
        ];
        source.roughness = surface.roughness;
        source.metalness = surface.metalness;
        source.normal_scale = surface.normal_scale;
        source.occlusion_strength = surface.occlusion_strength;
        colored = load(|maps| &mut maps.color, &surface.color_map);
        load(|maps| &mut maps.normal, &surface.normal_map);
        load(|maps| &mut maps.roughness, &surface.roughness_map);
        load(|maps| &mut maps.metalness, &surface.metalness_map);
        load(
            |maps| &mut maps.metallic_roughness,
            &surface.metallic_roughness_map,
        );
        load(|maps| &mut maps.emissive, &surface.emissive_mask);
        load(|maps| &mut maps.occlusion, &surface.occlusion_map);
    }
    if !colored && let Some(texture) = look.texture.as_deref() {
        load(|maps| &mut maps.color, texture);
    }
    source.maps = maps;
    if let Some(variant_name) = look.material_variant.as_deref() {
        let service = arena
            .iter()
            .find(|node| node.class == ClassId::Materials)
            .map(|node| node.id);
        let variant = arena.iter().find_map(|node| match &node.component {
            InstanceComponent::MaterialVariant(variant)
                if node.name == variant_name
                    && service.is_some_and(|service| arena.is_descendant_of(node.id, service)) =>
            {
                Some(variant)
            }
            _ => None,
        });
        if let Some(variant) = variant {
            stamp.add(&[variant.base_material]);
            stamp_text(&mut stamp, &variant.material_asset);
            stamp.add_floats([
                variant.metres_per_tile,
                variant.roughness,
                variant.metalness,
            ]);
            stamp.add(&serde_json::to_vec(&variant.channels).unwrap_or_default());
            stamp.add_floats(variant.shader_params.iter().flatten().copied());
            if variant.roughness >= 0.0 {
                source.roughness = variant.roughness;
            }
            if variant.metalness >= 0.0 {
                source.metalness = variant.metalness;
            }
            let code = variant.effective_shader(arena);
            stamp.add(code.as_bytes());
            if !code.trim().is_empty() {
                source.script = Some(Script {
                    code: code.to_owned(),
                    params: variant.shader_params.clone(),
                });
            }
            picture_request = Some(PictureRequest {
                asset: variant.material_asset.clone(),
                material: variant.base_material,
                roughness: (variant.roughness >= 0.0).then_some(variant.roughness),
                metalness: (variant.metalness >= 0.0).then_some(variant.metalness),
                tiling: (variant.metres_per_tile > 0.0).then_some(0.28 / variant.metres_per_tile),
                named_by: variant_name.to_owned(),
            });
        }
    }
    let picture_request = picture_request.unwrap_or_else(|| PictureRequest {
        asset: look.material_asset.as_deref().unwrap_or("").to_owned(),
        material: look.material,
        roughness: None,
        metalness: None,
        tiling: None,
        named_by: name.clone(),
    });
    Ok((
        BakeSource {
            material: source,
            picture_request,
            later,
        },
        issues,
        Stamped { stamp, files },
    ))
}

fn unreadable(reference: &str, error: &str) -> String {
    format!("{reference} could not be read: {error}")
}

fn uv_issue(mesh: &BakeMesh, name: &str) -> Option<String> {
    let outside = mesh
        .uvs
        .iter()
        .filter(|uv| uv.x < -1.0e-3 || uv.y < -1.0e-3 || uv.x > 1.001 || uv.y > 1.001)
        .count();
    (outside > 0).then(|| {
        format!(
            "{name} has UVs outside the 0–1 range ({outside} corners). Unwrap the mesh and bake again to avoid overlapping texels"
        )
    })
}

struct Made {
    files: Vec<(String, Vec<u8>)>,
    stamp: u64,
    covered: usize,
    missed: usize,
    issues: Vec<String>,
}

impl StudioHost {
    fn bake_path(&self, content: &str) -> Result<(AssetPath, PathBuf), HostFailure> {
        let path = AssetPath::parse(content).map_err(|error| refused(error.to_string()))?;
        if path.kind() != AssetKind::Bake {
            return Err(refused(format!("{content} is not a bake")));
        }
        let file = path.join(&self.assets_root());
        Ok((path, file))
    }

    fn read_bake(&self, content: &str) -> Result<(AssetPath, PathBuf, Bake), HostFailure> {
        let (path, file) = self.bake_path(content)?;
        let bytes = asterune_platform::fs::read(&file)
            .map_err(|error| HostFailure::new("missing", format!("{content}: {error}")))?;
        let bake = Bake::parse(&bytes)
            .map_err(|error| HostFailure::new("unreadable", format!("{content}: {error}")))?;
        Ok((path, file, bake))
    }

    pub(super) fn resolve_source(&self, path: &str) -> Result<InstanceId, String> {
        let project = self.project.borrow();
        let document = project.document();
        paths::resolve_path(document.arena(), document.root(), path)
            .ok_or_else(|| format!("Bake source missing: {path}"))
    }

    fn source_path(&self, id: InstanceId) -> Result<String, HostFailure> {
        let project = self.project.borrow();
        let document = project.document();
        paths::instance_path(document.arena(), document.root(), id)
            .ok_or_else(|| refused(format!("Instance {id} is missing from the scene")))
    }

    fn bake_stamp(&self, bake: &Bake) -> Result<u64, String> {
        let open = self
            .project
            .borrow()
            .scene_key()
            .unwrap_or_default()
            .to_owned();
        if !bake.place.is_empty() && !open.is_empty() && bake.place != open {
            return Err(format!("Open scene {} to edit this bake", bake.place));
        }
        let mut settings = Stamp::default();
        settings.add(&serde_json::to_vec(&bake.job).unwrap_or_default());
        settings.add_floats([bake.width as f32, bake.height as f32, bake.padding as f32]);
        let key = settings.finish();
        let moment = {
            let project = self.project.borrow();
            (
                project.document().load_token(),
                project.document().revision(),
            )
        };
        let mut stamps = self.bakes.stamps.borrow_mut();
        if (stamps.0, stamps.1) != moment {
            *stamps = (moment.0, moment.1, HashMap::new());
        }
        let stamped = match stamps.2.get(&key) {
            Some(held) => held.clone(),
            None => {
                let made = self.document_stamp(bake, settings);
                stamps.2.insert(key, made.clone());
                made
            }
        }?;
        drop(stamps);
        let mut stamp = stamped.stamp;
        for file in &stamped.files {
            stamp_modified(&mut stamp, file);
        }
        Ok(stamp.finish())
    }

    fn document_stamp(&self, bake: &Bake, mut stamp: Stamp) -> Result<Stamped, String> {
        let mut files = Vec::new();
        for path in bake.job.sources() {
            let id = self.resolve_source(path)?;
            let project = self.project.borrow();
            let mut mesh = source_stamp(project.document(), id)?;
            stamp.add(&mesh.stamp.finish().to_le_bytes());
            files.append(&mut mesh.files);
            if matches!(bake.job, Job::Material { .. }) {
                let (_, _, mut material) = material_source(project.document(), id, false)?;
                stamp.add(&material.stamp.finish().to_le_bytes());
                files.append(&mut material.files);
            }
        }
        Ok(Stamped { stamp, files })
    }

    fn bake_view(&self, path: &AssetPath, bake: &Bake) -> BakeView {
        let content = path.content_id();
        let running = self
            .bakes
            .running
            .borrow()
            .get(&content)
            .is_some_and(|task| self.tasks.borrow().is_live(*task));
        let (stamp, problem) = match self.bake_stamp(bake) {
            Ok(stamp) => (Some(stamp), None),
            Err(problem) => (None, Some(problem)),
        };
        let (low, high, target, distance, samples, occlusion_distance, choices) = match &bake.job {
            Job::Maps {
                low,
                high,
                distance,
                samples,
                occlusion_distance,
                ..
            } => (
                Some(low.clone()),
                Some(high.clone()),
                None,
                Some(*distance),
                Some(*samples),
                Some(*occlusion_distance),
                MapKind::ALL
                    .iter()
                    .map(|map| map.name().to_owned())
                    .collect(),
            ),
            Job::Material { target, .. } => (
                None,
                None,
                Some(target.clone()),
                None,
                None,
                None,
                MaterialMap::ALL
                    .iter()
                    .map(|map| map.name().to_owned())
                    .collect(),
            ),
        };
        BakeView {
            path: content,
            name: path.stem().to_owned(),
            kind: kind_of(bake).to_owned(),
            low,
            high,
            target,
            maps: bake.job.outputs().into_iter().map(str::to_owned).collect(),
            choices,
            width: bake.width,
            height: bake.height,
            padding: bake.padding,
            distance,
            samples,
            occlusion_distance,
            apply: bake.apply,
            far_level: matches!(bake.job, Job::Material { .. }).then_some(bake.far_level),
            outputs: bake
                .outputs
                .iter()
                .map(|output| BakeOutput {
                    map: output.map.clone(),
                    file: output.file.clone(),
                })
                .collect(),
            stale: bake.made_from == 0 || stamp.is_some_and(|stamp| stamp != bake.made_from),
            running,
            problem,
        }
    }

    pub(super) fn view_bake(&self, content: &str) -> Result<BakeView, HostFailure> {
        let (path, _, bake) = self.read_bake(content)?;
        Ok(self.bake_view(&path, &bake))
    }

    pub(super) fn list_bakes(&self) -> Vec<BakeView> {
        let mut found: Vec<AssetPath> = self
            .disk_looks
            .assets(&self.assets_root())
            .assets
            .iter()
            .map(|asset| asset.path.clone())
            .filter(|path| path.kind() == AssetKind::Bake)
            .collect();
        found.sort();
        found
            .into_iter()
            .filter_map(|path| self.view_bake(&path.content_id()).ok())
            .collect()
    }

    fn write_bake(
        &self,
        label: &str,
        file: PathBuf,
        before: Option<Vec<u8>>,
        bake: &Bake,
    ) -> Result<(), HostFailure> {
        let after = bake.to_bytes();
        write_file(&file, &after).map_err(|error| HostFailure::new("failed", error))?;
        let step = FileStep {
            files: vec![(file, before, Some(after))],
        };
        self.bakes
            .history
            .record(self.project.borrow_mut().document_mut(), label, step);
        self.bakes.revision.set(self.bakes.revision.get() + 1);
        self.assets_changed(Some(AssetKind::Bake));
        Ok(())
    }

    fn free_bake_name(&self, name: &str) -> String {
        let clean: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let clean = if clean.is_empty() {
            "Bake".to_owned()
        } else {
            clean
        };
        let root = self.assets_root();
        (1..)
            .map(|n| {
                if n == 1 {
                    clean.clone()
                } else {
                    format!("{clean}{n}")
                }
            })
            .find(|candidate| {
                AssetPath::new(AssetKind::Bake, &[FOLDER], &format!("{candidate}.bake"))
                    .is_ok_and(|path| !asterune_platform::fs::exists(path.join(&root)))
            })
            .expect("some name is free")
    }

    fn create_bake(&self, name: &str, mut bake: Bake, run: bool) -> Result<BakeView, HostFailure> {
        bake.place = self
            .project
            .borrow()
            .scene_key()
            .unwrap_or_default()
            .to_owned();
        let name = self.free_bake_name(name);
        let path = AssetPath::new(AssetKind::Bake, &[FOLDER], &format!("{name}.bake"))
            .map_err(|error| refused(error.to_string()))?;
        let file = path.join(&self.assets_root());
        self.write_bake(&format!("New bake {name}"), file, None, &bake)?;
        let content = path.content_id();
        if run {
            self.run_bake(&content)?;
        }
        self.view_bake(&content)
    }

    fn new_map_bake(&self, request: NewMapsRequest) -> Result<BakeView, HostFailure> {
        let high_id = request.high.unwrap_or(request.low);
        let low = self.source_path(request.low)?;
        let high = self.source_path(high_id)?;
        {
            let project = self.project.borrow();
            for id in [request.low, high_id] {
                source_mesh(project.document(), id).map_err(refused)?;
            }
        }
        let name = request
            .name
            .unwrap_or_else(|| low.rsplit('/').next().unwrap_or("Bake").to_owned());
        let mut bake = Bake::maps(&low, &high);
        if high_id == request.low
            && let Job::Maps { maps, .. } = &mut bake.job
        {
            *maps = vec![
                MapKind::Occlusion,
                MapKind::Curvature,
                MapKind::UvMask,
                MapKind::UvIslands,
            ];
        }
        self.create_bake(&name, bake, request.run.unwrap_or(true))
    }

    fn new_material_bake(&self, request: NewMaterialRequest) -> Result<BakeView, HostFailure> {
        let target = self.source_path(request.id)?;
        {
            let project = self.project.borrow();
            source_mesh(project.document(), request.id).map_err(refused)?;
            material_source(project.document(), request.id, false).map_err(refused)?;
        }
        let name = request
            .name
            .unwrap_or_else(|| format!("{}Material", target.rsplit('/').next().unwrap_or("Bake")));
        self.create_bake(&name, Bake::material(&target), request.run.unwrap_or(true))
    }

    fn bake_from_selection(&self, kind: BakeKind) -> Result<BakeView, HostFailure> {
        let ids: Vec<InstanceId> = self.project.borrow().document().selection().collect();
        match kind {
            BakeKind::Material => {
                let [id] = ids[..] else {
                    return Err(refused("select one Object to bake its material"));
                };
                self.new_material_bake(NewMaterialRequest {
                    id,
                    name: None,
                    run: Some(true),
                })
            }
            BakeKind::Maps => {
                let (a, b) = match ids[..] {
                    [id] => (id, id),
                    [a, b] => (a, b),
                    _ => {
                        return Err(refused(
                            "Select a high-poly source and a low-poly target, or one Object to bake onto itself",
                        ));
                    }
                };
                let triangles = |id: InstanceId| -> Result<usize, HostFailure> {
                    let project = self.project.borrow();
                    source_mesh(project.document(), id)
                        .map(|(mesh, _)| mesh.triangle_count())
                        .map_err(refused)
                };
                let (low, high) = if triangles(a)? <= triangles(b)? {
                    (a, b)
                } else {
                    (b, a)
                };
                self.new_map_bake(NewMapsRequest {
                    low,
                    high: Some(high),
                    name: None,
                    run: Some(true),
                })
            }
        }
    }

    fn set_bake(&self, content: &str, request: BakeChanges) -> Result<BakeView, HostFailure> {
        let (path, file, mut bake) = self.read_bake(content)?;
        let before = bake.to_bytes();
        if let Some(width) = request.width {
            bake.width = width;
        }
        if let Some(height) = request.height {
            bake.height = height;
        }
        if let Some(padding) = request.padding {
            bake.padding = padding;
        }
        if let Some(apply) = request.apply {
            bake.apply = apply;
        }
        if let Some(level) = request.far_level {
            if !matches!(bake.job, Job::Material { .. }) {
                return Err(refused(
                    "Only a material bake can override the material at distant LODs",
                ));
            }
            bake.far_level = level.min(8);
        }
        match &mut bake.job {
            Job::Maps {
                low,
                high,
                maps,
                distance,
                samples,
                occlusion_distance,
            } => {
                if let Some(names) = &request.maps {
                    *maps = names
                        .iter()
                        .map(|name| {
                            MapKind::from_name(name)
                                .ok_or_else(|| refused(format!("Bake map not found: {name}")))
                        })
                        .collect::<Result<_, _>>()?;
                    maps.sort();
                    maps.dedup();
                }
                if let Some(value) = request.distance {
                    *distance = value;
                }
                if let Some(value) = request.samples {
                    *samples = value;
                }
                if let Some(value) = request.occlusion_distance {
                    *occlusion_distance = value;
                }
                if let Some(value) = request.low {
                    *low = value;
                }
                if let Some(value) = request.high {
                    *high = value;
                }
            }
            Job::Material { target, maps } => {
                if let Some(names) = &request.maps {
                    *maps = names
                        .iter()
                        .map(|name| {
                            MaterialMap::from_name(name)
                                .ok_or_else(|| refused(format!("Bake map not found: {name}")))
                        })
                        .collect::<Result<_, _>>()?;
                    maps.sort();
                    maps.dedup();
                }
                if let Some(value) = request.target {
                    *target = value;
                }
            }
        }
        bake.check().map_err(refused)?;
        if bake.to_bytes() != before {
            self.write_bake(
                &format!("Change bake {}", path.stem()),
                file,
                Some(before),
                &bake,
            )?;
        }
        Ok(self.bake_view(&path, &bake))
    }

    pub(super) fn run_bake(&self, content: &str) -> Result<Started, HostFailure> {
        let (path, _, bake) = self.read_bake(content)?;
        let content = &path.content_id();
        if let Some(task) = self.bakes.running.borrow().get(content)
            && self.tasks.borrow().is_live(*task)
        {
            return Ok(Started { task: *task });
        }
        let stamp = self.bake_stamp(&bake).map_err(refused)?;
        let name = path.stem().to_owned();
        enum Inputs {
            Maps(BakeMesh, BakeMesh, asterune_bake::MapSettings, Vec<String>),
            Material(
                BakeMesh,
                BakeSource,
                asterune_bake::MaterialSettings,
                Vec<String>,
            ),
        }
        let inputs = {
            match &bake.job {
                Job::Maps { low, high, .. } => {
                    let (low_id, high_id) = (
                        self.resolve_source(low).map_err(refused)?,
                        self.resolve_source(high).map_err(refused)?,
                    );
                    let project = self.project.borrow();
                    let (low_mesh, _) = source_mesh(project.document(), low_id).map_err(refused)?;
                    let (high_mesh, _) =
                        source_mesh(project.document(), high_id).map_err(refused)?;
                    let issues = uv_issue(&low_mesh, low).into_iter().collect();
                    Inputs::Maps(
                        low_mesh,
                        high_mesh,
                        bake.map_settings().expect("a map bake"),
                        issues,
                    )
                }
                Job::Material { target, .. } => {
                    let id = self.resolve_source(target).map_err(refused)?;
                    let project = self.project.borrow();
                    let (mesh, transform) = source_mesh(project.document(), id).map_err(refused)?;
                    let (mut source, mut issues, _) =
                        material_source(project.document(), id, true).map_err(refused)?;
                    issues.extend(uv_issue(&mesh, target));
                    source.material.to_object = transform.inverse();
                    Inputs::Material(
                        mesh,
                        source,
                        bake.material_settings().expect("a material bake"),
                        issues,
                    )
                }
            }
        };
        let content_owned = content.to_owned();
        let spec = self
            .task("bake.run", format!("Baking {name}"))
            .icon("bake")
            .writes()
            .supersede(format!("bake.run:{content}"))
            .retry("bake.run", &json!({ "path": content }));
        let finished_content = content_owned.clone();
        let task = self.run_document_task_waiting(
            spec,
            move |_: &StudioHost| {
                Ok(move |context: TaskContext| async move {
                    let progress = |fraction: f32| {
                        context.progress(fraction * 0.9);
                        !context.cancelled()
                    };
                    let fail = |error: String| TaskError::from(anyhow::anyhow!("{error}"));
                    let (width, height, maps, covered, missed, issues) = match inputs {
                        Inputs::Maps(low, high, settings, issues) => {
                            context.stage("Casting rays");
                            let baked =
                                asterune_bake::bake_maps_with(&low, &high, &settings, &progress)
                                    .map_err(fail)?;
                            let maps: Vec<(String, Vec<[f32; 4]>)> = baked
                                .maps
                                .into_iter()
                                .map(|map| (map.kind.name().to_owned(), map.texels))
                                .collect();
                            (
                                baked.width,
                                baked.height,
                                maps,
                                baked.covered,
                                baked.missed,
                                issues,
                            )
                        }
                        Inputs::Material(mesh, source, settings, mut issues) => {
                            context.stage("Sampling the material");
                            let BakeSource {
                                material: mut source,
                                picture_request,
                                later,
                            } = source;
                            for (map, reference) in later {
                                match asterune_texture_graph::load_project_image_when_made(
                                    &reference,
                                )
                                .await
                                {
                                    Ok(picture) => *map(&mut source.maps) = Some(picture),
                                    Err(error) => issues.push(unreadable(&reference, &error)),
                                }
                            }
                            match picture_request.load() {
                                Ok(pictures) => source.pictures = pictures,
                                Err(issue) => issues.push(issue),
                            }
                            let baked = asterune_bake::bake_material(
                                &mesh,
                                &source,
                                &settings,
                                asterune_texture_graph::shader_runner(),
                                &progress,
                            )
                            .await
                            .map_err(fail)?;
                            issues.extend(baked.issues);
                            let maps: Vec<(String, Vec<[f32; 4]>)> = baked
                                .maps
                                .into_iter()
                                .map(|(map, texels)| (map.name().to_owned(), texels))
                                .collect();
                            (baked.width, baked.height, maps, baked.covered, 0, issues)
                        }
                    };
                    context.stage("Writing maps");
                    let mut files = Vec::new();
                    for (map, texels) in maps {
                        let bytes = asterune_bake::png(width, height, &texels).map_err(fail)?;
                        files.push((map, bytes));
                    }
                    context.progress(1.0);
                    Ok(Made {
                        files,
                        stamp,
                        covered,
                        missed,
                        issues,
                    })
                })
            },
            move |host: &StudioHost, made: Made| {
                host.bakes.running.borrow_mut().remove(&finished_content);
                let message = host
                    .finish_bake(&finished_content, made)
                    .map_err(|error| TaskError::from(anyhow::anyhow!("{}", error.message)))?;
                Ok(Commit::Done {
                    message: Some(message),
                    reveal: None,
                })
            },
        );
        self.bakes.running.borrow_mut().insert(content_owned, task);
        self.bakes.revision.set(self.bakes.revision.get() + 1);
        Ok(Started { task })
    }

    fn finish_bake(&self, content: &str, made: Made) -> Result<String, HostFailure> {
        let (path, file, mut bake) = self.read_bake(content)?;
        let name = path.stem().to_owned();
        let root = self.assets_root();
        let mut outputs = Vec::new();
        for (map, bytes) in &made.files {
            let image = AssetPath::new(
                AssetKind::Image,
                &["Images", FOLDER, &name],
                &format!("{name}_{map}.png"),
            )
            .map_err(|error| refused(error.to_string()))?;
            write_file(&image.join(&root), bytes)
                .map_err(|error| HostFailure::new("failed", error))?;
            outputs.push(Output {
                map: map.clone(),
                file: image.content_id(),
            });
        }
        bake.outputs = outputs;
        bake.made_from = made.stamp;
        write_file(&file, &bake.to_bytes()).map_err(|error| HostFailure::new("failed", error))?;
        assets::touch_assets(bake.outputs.iter().map(|output| output.file.clone()));
        self.assets_changed(Some(AssetKind::Image));
        let mut applied = false;
        if bake.apply {
            let target = match &bake.job {
                Job::Maps { low, .. } => low.clone(),
                Job::Material { target, .. } => target.clone(),
            };
            if let Ok(id) = self.resolve_source(&target) {
                let maps: Vec<(&str, String)> = bake
                    .outputs
                    .iter()
                    .filter_map(|output| {
                        surface_map(&bake.job, &output.map).map(|map| (map, output.file.clone()))
                    })
                    .collect();
                if !maps.is_empty() {
                    let mut project = self.project.borrow_mut();
                    let document = project.document_mut();
                    let label = format!("Use {name}'s maps");
                    applied = match bake.job {
                        Job::Maps { .. } => document.use_surface_maps(&label, id, &maps),
                        Job::Material { .. } if bake.far_level > 0 => {
                            document.use_far_look(&label, id, &maps, bake.far_level)
                        }
                        Job::Material { .. } => document.use_baked_material(&label, id, &maps),
                    }
                    .map_err(|error| refused(format!("{error:#}")))?;
                    drop(project);
                    self.announce_document();
                }
            }
        }
        for issue in &made.issues {
            self.push(json!({ "kind": "output", "text": format!("{name}: {issue}"), "severity": "warning", "source": "Bake" }));
        }
        self.bakes.revision.set(self.bakes.revision.get() + 1);
        let mut message = format!("{} maps, {} texels", made.files.len(), made.covered);
        if made.missed > 0 {
            message.push_str(&format!(
                ". Rays missed the source mesh for {} texels. Increase Distance",
                made.missed
            ));
        }
        if applied {
            message.push_str(". Applied maps to the Object");
        }
        Ok(message)
    }

    pub(super) fn bake_history_moved(&self, token: u64, undone: bool) -> bool {
        if self
            .put_files_back(&self.bakes.history, token, undone, "Bake")
            .is_none()
        {
            return false;
        }
        self.bakes.revision.set(self.bakes.revision.get() + 1);
        self.assets_changed(Some(AssetKind::Bake));
        true
    }

    pub(super) fn agent_bake(&self, args: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
        use asterune_game_core::Payload;
        let failed = |error: HostFailure| anyhow::anyhow!("{}", error.message);
        let action = args.text("action").unwrap_or("list");
        let path = || {
            args.text("path")
                .ok_or_else(|| anyhow::anyhow!("{action} requires a bake path"))
        };
        Ok(match action {
            "list" => serde_json::to_value(self.list_bakes())?,
            "view" => serde_json::to_value(self.view_bake(path()?).map_err(failed)?)?,
            "maps" => {
                let low = args
                    .uint("low")
                    .ok_or_else(|| anyhow::anyhow!("maps requires a target Object ID (low)"))?;
                serde_json::to_value(
                    self.new_map_bake(NewMapsRequest {
                        low,
                        high: args.uint("high"),
                        name: args.text("name").map(str::to_owned),
                        run: args.get("run").and_then(serde_json::Value::as_bool),
                    })
                    .map_err(failed)?,
                )?
            }
            "material" => {
                let id = args
                    .uint("id")
                    .ok_or_else(|| anyhow::anyhow!("material requires an Object ID (id)"))?;
                serde_json::to_value(
                    self.new_material_bake(NewMaterialRequest {
                        id,
                        name: args.text("name").map(str::to_owned),
                        run: args.get("run").and_then(serde_json::Value::as_bool),
                    })
                    .map_err(failed)?,
                )?
            }
            "set" => {
                let mut request = args.clone();
                if let Some(fields) = request.as_object_mut() {
                    fields.remove("action");
                }
                let changes: BakeChanges = serde_json::from_value(request)?;
                serde_json::to_value(self.set_bake(path()?, changes).map_err(failed)?)?
            }
            "run" => json!({ "task": self.run_bake(path()?).map_err(failed)?.task }),
            "lightmaps" => {
                let quality = args
                    .text("quality")
                    .and_then(asterune_game_core::baked_lighting::BakeQuality::parse)
                    .unwrap_or_default();
                json!({ "task": self.bake_lightmaps(quality, false).map_err(|error| anyhow::anyhow!(error))? })
            }
            "lightmapStatus" => serde_json::to_value(self.lightmap_status())?,
            other => anyhow::bail!("bake has no action {other}"),
        })
    }
}

fn surface_map(job: &Job, map: &str) -> Option<&'static str> {
    match job {
        Job::Maps { .. } => match MapKind::from_name(map)? {
            MapKind::Normal => Some("NormalMap"),
            MapKind::Occlusion => Some("OcclusionMap"),
            _ => None,
        },
        Job::Material { .. } => MaterialMap::from_name(map).map(MaterialMap::surface_map),
    }
}

pub(crate) static BAKES: Domain<StudioHost, HostFailure> = Domain {
    name: "Bakes",
    doc: "Bakes mesh detail and material textures in background tasks.",
    source: "crates/studio/src/host/bakes.rs",
    codes: &["malformed", "missing", "unreadable", "refused"],
    operations: &[
        operation!("bake.list" => "list", "Every bake in the project.", () => Vec<BakeView>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.list_bakes()), HostFailure::malformed),
        operation!("bake.view" => "view", "One bake (its content id).", PathRequest => BakeView,
            |host: &StudioHost, request: PathRequest| host.view_bake(&request.path), HostFailure::malformed),
        operation!("bake.revision" => "revision", "Moves on whenever a bake is made, changed or run.", () => u64,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.bakes.revision.get()), HostFailure::malformed),
        operation!("bake.newMaps" => "newMaps", "A bake of maps from `high` onto `low` (one undo step), run at once unless `run` is false.", NewMapsRequest => BakeView,
            |host: &StudioHost, request: NewMapsRequest| host.new_map_bake(request), HostFailure::malformed),
        operation!("bake.newMaterial" => "newMaterial", "A bake of an Object's material into plain maps (one undo step), run at once unless `run` is false.", NewMaterialRequest => BakeView,
            |host: &StudioHost, request: NewMaterialRequest| host.new_material_bake(request), HostFailure::malformed),
        operation!("bake.fromSelection" => "fromSelection", "A bake from the selection, run at once: Maps from the more detailed of two Objects onto the other, or one Object's Material.", FromSelectionRequest => BakeView,
            |host: &StudioHost, request: FromSelectionRequest| host.bake_from_selection(request.kind), HostFailure::malformed),
        operation!("bake.set" => "set", "Changes a bake's settings (one undo step).", SetRequest => BakeView,
            |host: &StudioHost, request: SetRequest| host.set_bake(&request.path, request.changes), HostFailure::malformed),
        operation!("bake.run" => "run", "Runs a bake as a background task: its task.", PathRequest => Started,
            |host: &StudioHost, request: PathRequest| host.run_bake(&request.path), HostFailure::malformed),
    ],
    events: &[],
};
