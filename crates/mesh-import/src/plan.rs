use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{Result, bail};
use asterune_geometry::mesh::DEFAULT_SMOOTH_ANGLE;
use asterune_geometry::{EPSILON, EditableMesh};
use glam::{Affine3A, Mat3, Mat4, Quat, Vec3};

use crate::polygons::Points;
use crate::scene::{ChannelPath, ImportedMaterial, ImportedScene, Primitive, SourceFormat, UpAxis};
use crate::texture::ImportedTexture;
use crate::{polygons, skin};

mod lighting;
pub use lighting::{PlanCamera, PlanEnvironment, PlanLight, PlanLightKind, PlanSun};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Grouping {
    #[default]
    Faithful,
    ByMaterial,
    Single,
}

impl Grouping {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "faithful" => Self::Faithful,
            "material" => Self::ByMaterial,
            "single" => Self::Single,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Faithful => "faithful",
            Self::ByMaterial => "material",
            Self::Single => "single",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Polygons {
    #[default]
    Rebuild,
    Keep,
}

#[derive(Clone, Debug)]
pub struct ImportOptions {
    pub scale: f32,
    pub fit: Option<f32>,
    pub up: Option<UpAxis>,
    pub grouping: Grouping,
    pub polygons: Polygons,
    pub weld: Option<f32>,
    pub coplanar_angle: f32,
    pub smooth_angle: f32,
    pub materials: bool,
    pub max_triangles: usize,
    pub anchored: bool,
    pub colliders: bool,
    pub skeleton: bool,
    pub animations: bool,
    pub lights: bool,
    pub cameras: bool,
    pub emissive_lights: Option<bool>,
    pub emissive_light_scale: f32,
    pub max_surface_lights: Option<usize>,
    pub environment: Option<bool>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            fit: None,
            up: None,
            grouping: Grouping::default(),
            polygons: Polygons::default(),
            weld: None,
            coplanar_angle: 0.5,
            smooth_angle: DEFAULT_SMOOTH_ANGLE,
            materials: true,
            max_triangles: 12_000_000,
            anchored: true,
            colliders: true,
            skeleton: true,
            animations: true,
            lights: true,
            cameras: true,
            emissive_lights: None,
            emissive_light_scale: 1.0,
            max_surface_lights: None,
            environment: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlanPart {
    pub mesh: EditableMesh,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub color: [f32; 3],
    pub transparency: f32,
    pub anchored: bool,
    pub material: Option<String>,
    pub surface: Option<ImportedMaterial>,
    pub collision_only: bool,
    pub can_collide: bool,
    pub skin: Option<PlanSkin>,
    pub morphs: Vec<PlanMorph>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanMorph {
    pub name: String,
    pub weight: f32,
    pub deltas: Vec<Vec3>,
}

#[derive(Clone, Debug)]
pub struct PlanSkin {
    pub bones: Vec<usize>,
    pub weights: Vec<Vec<(u8, f32)>>,
}

pub const MAX_SKIN_BONES: usize = 128;

pub const MAX_MORPHS: usize = 64;

#[derive(Clone, Debug)]
pub struct PlanNode {
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    pub part: Option<PlanPart>,
    pub children: Vec<PlanNode>,
}

impl PlanNode {
    fn group(name: impl Into<String>, (position, rotation): (Vec3, Quat)) -> Self {
        Self {
            name: name.into(),
            position,
            rotation,
            part: None,
            children: Vec::new(),
        }
    }

    fn leaf(name: impl Into<String>, part: PlanPart) -> Self {
        Self {
            name: name.into(),
            position: part.position,
            rotation: part.rotation,
            part: Some(part),
            children: Vec::new(),
        }
    }

    pub fn parts(&self) -> usize {
        usize::from(self.part.is_some()) + self.children.iter().map(PlanNode::parts).sum::<usize>()
    }

    fn longest(&self) -> f32 {
        let own = self
            .part
            .as_ref()
            .map_or(0.0, |part| part.size.max_element());
        self.children
            .iter()
            .map(PlanNode::longest)
            .fold(own, f32::max)
    }

    fn triangles(&self) -> usize {
        self.part
            .as_ref()
            .map(|part| part.mesh.triangle_count())
            .unwrap_or(0)
            + self.children.iter().map(PlanNode::triangles).sum::<usize>()
    }

    fn faces(&self) -> usize {
        self.part
            .as_ref()
            .map(|part| part.mesh.face_count())
            .unwrap_or(0)
            + self.children.iter().map(PlanNode::faces).sum::<usize>()
    }

    fn vertices(&self) -> usize {
        self.part
            .as_ref()
            .map(|part| part.mesh.vertex_count())
            .unwrap_or(0)
            + self.children.iter().map(PlanNode::vertices).sum::<usize>()
    }
}

#[derive(Clone, Debug)]
pub struct PlanBone {
    pub name: String,
    pub parent: Option<usize>,
    pub pivot: Vec3,
    pub orientation: Quat,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub marker: bool,
    pub anchored: bool,
    pub can_collide: bool,
    pub held: Vec<PlanNode>,
}

#[derive(Clone, Debug)]
pub struct PlanSkeleton {
    pub name: String,
    pub bones: Vec<PlanBone>,
    pub root: usize,
}

impl PlanSkeleton {
    fn held(&self) -> impl Iterator<Item = &PlanNode> {
        self.bones.iter().flat_map(|bone| &bone.held)
    }
}

#[derive(Clone, Debug)]
pub struct ImportReport {
    pub name: String,
    pub format: SourceFormat,
    pub parts: usize,
    pub triangles: usize,
    pub faces: usize,
    pub vertices: usize,
    pub materials: usize,
    pub textures: usize,
    pub texture_bytes: usize,
    pub bones: usize,
    pub animations: usize,
    pub lights: usize,
    pub emissive_materials: usize,
    pub surface_lights: usize,
    pub cameras: usize,
    pub bounds: (Vec3, Vec3),
    pub size: Vec3,
    pub rebuilt: (usize, usize),
    pub warnings: Vec<String>,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let size = self.size;
        format!(
            "{}: {} part(s), {} face(s), {} triangle(s), {:.2} × {:.2} × {:.2} m",
            self.format.label(),
            self.parts,
            self.faces,
            self.triangles,
            size.x,
            size.y,
            size.z
        )
    }
}

#[derive(Clone, Debug)]
pub struct ImportPlan {
    pub root: PlanNode,
    pub skeleton: Option<PlanSkeleton>,
    pub clips: Vec<PlanClip>,
    pub report: ImportReport,
    pub textures: Vec<ImportedTexture>,
    pub lights: Vec<PlanLight>,
    pub cameras: Vec<PlanCamera>,
    pub sun: Option<PlanSun>,
    pub environment: Option<PlanEnvironment>,
}

#[derive(Clone, Debug)]
pub struct PlanClip {
    pub name: String,
    pub length: f32,
    pub times: Vec<f32>,
    pub tracks: Vec<PlanTrack>,
}

#[derive(Clone, Debug)]
pub struct PlanTrack {
    pub bone: usize,
    pub keys: Vec<(Vec3, Quat)>,
    pub scales: Vec<Vec3>,
}

impl PlanClip {
    pub fn moves_bone(&self, bone: usize) -> bool {
        self.tracks.iter().any(|track| track.bone == bone)
    }
}

pub(crate) const CLIP_RATE: f32 = 30.0;
const KEEP_POSITION: f32 = 1.0e-3;
const KEEP_OF_SIZE: f32 = 5.0e-4;
const KEEP_ANGLE: f32 = 0.002;
const KEEP_STRETCH: f32 = 1.0e-3;

pub fn plan(scene: &ImportedScene, options: &ImportOptions) -> Result<ImportPlan> {
    if scene.is_empty() {
        bail!("there are no surfaces in this file to import");
    }
    if !scene.unit_scale.is_finite() || scene.unit_scale <= 0.0 {
        bail!("this model's unit scale is not a finite positive number");
    }
    if !options.scale.is_finite()
        || options.scale <= 0.0
        || options
            .fit
            .is_some_and(|fit| !fit.is_finite() || fit <= 0.0)
        || options
            .weld
            .is_some_and(|weld| !weld.is_finite() || weld < 0.0)
        || !options.coplanar_angle.is_finite()
        || !options.smooth_angle.is_finite()
        || !options.emissive_light_scale.is_finite()
        || options.emissive_light_scale < 0.0
    {
        bail!("the import options must contain finite, positive sizes and finite angles");
    }
    if scene.lights.iter().any(|light| {
        !light.intensity.is_finite()
            || light.color.iter().any(|channel| !channel.is_finite())
            || !light.direction.is_finite()
            || light.range.is_some_and(|range| !range.is_finite())
            || match light.kind {
                crate::scene::LightKind::Spot { inner, outer } => {
                    !inner.is_finite() || !outer.is_finite()
                }
                crate::scene::LightKind::Area { width, height } => {
                    !width.is_finite() || !height.is_finite()
                }
                _ => false,
            }
    }) || scene.cameras.iter().any(|camera| {
        !camera.fov.is_finite() || !camera.forward.is_finite() || !camera.up.is_finite()
    }) {
        bail!("this model contains non-finite light or camera data");
    }
    if scene.nodes.iter().any(|node| !node.transform.is_finite())
        || scene
            .meshes
            .iter()
            .flat_map(|mesh| &mesh.primitives)
            .any(|primitive| {
                primitive.positions.iter().any(|point| !point.is_finite())
                    || primitive.uvs.iter().any(|uv| !uv.is_finite())
            })
    {
        bail!("this model contains non-finite vertex data or transforms");
    }
    if scene.materials.iter().any(|material| {
        material
            .base_color
            .iter()
            .chain(material.emissive.iter())
            .any(|value| !value.is_finite())
            || [
                material.metallic,
                material.roughness,
                material.alpha_cutoff,
                material.normal_scale,
                material.occlusion_strength,
                material.transmission,
                material.ior,
            ]
            .iter()
            .any(|value| !value.is_finite())
            || material
                .emissive_average
                .is_some_and(|average| average.iter().any(|value| !value.is_finite()))
    }) {
        bail!("this model contains non-finite material data");
    }
    if scene.environment.as_ref().is_some_and(|environment| {
        !environment.intensity.is_finite()
            || environment.intensity < 0.0
            || !environment.sky_level.is_finite()
            || environment.sky_level <= 0.0
            || environment.sun.is_some_and(|sun| !sun.is_finite())
    }) {
        bail!("this model contains invalid environment data");
    }
    let placed_triangles = scene.flatten().iter().try_fold(0usize, |total, (node, _)| {
        let triangles = scene.nodes[*node]
            .mesh
            .and_then(|mesh| scene.meshes.get(mesh))
            .map_or(0, crate::scene::ImportedMesh::triangle_count);
        total.checked_add(triangles)
    });
    let triangles = placed_triangles
        .unwrap_or(usize::MAX)
        .max(scene.triangle_count());
    if triangles > options.max_triangles {
        bail!(
            "model has ~{} triangles (limit: {}); decimate it or import in pieces",
            triangles,
            options.max_triangles
        );
    }

    let up = options.up.unwrap_or(scene.up);
    let unit = scene.unit_scale * options.scale;
    if !unit.is_finite() {
        bail!("this model's unit conversion is too large to represent");
    }
    let to_world = Mat4::from_scale(Vec3::splat(unit)) * up.to_y_up();

    let mut warnings = scene.warnings.clone();
    for material in scene
        .materials
        .iter()
        .filter(|m| m.texture_average.is_some() && m.color_texture.is_none())
    {
        warnings.push(format!(
            "texture '{}' is available only as an average color",
            material.texture_name.as_deref().unwrap_or("unnamed")
        ));
    }
    let textures: Vec<_> = if options.materials {
        let mut unique = std::collections::BTreeMap::new();
        for material in &scene.materials {
            for texture in material.textures() {
                unique
                    .entry(texture.content_id.clone())
                    .or_insert_with(|| texture.clone());
            }
        }
        unique.into_values().collect()
    } else {
        Vec::new()
    };

    let mut builder = Builder {
        scene,
        options,
        to_world,
        up_turn: Quat::from_mat4(&up.to_y_up()),
        surfaces: Vec::new(),
        bones: Vec::new(),
        rests: skin::bones(scene),
        weld: options.weld.unwrap_or_else(|| weld_for(scene)),
        warnings,
        merged_from: 0,
        merged_to: 0,
        fitted: None,
    };
    builder.derive_bones();
    builder.collect();
    if builder.surfaces.is_empty() {
        bail!("every surface in this file was empty once its triangles were welded");
    }
    if scene.is_rigged() && builder.bones.is_empty() {
        builder.warnings.push(
            "skeleton was not imported; rigged model imported as static geometry in bind pose"
                .to_owned(),
        );
    }

    if let Some(fit) = options.fit.filter(|fit| *fit > 0.0) {
        builder.fit(fit);
    }

    let bounds = builder.bounds().unwrap_or((Vec3::ZERO, Vec3::ZERO));
    let clips = if options.animations && !builder.bones.is_empty() {
        builder.clips()
    } else {
        Vec::new()
    };
    let skeleton = builder.assemble_skeleton();
    let (mut root, size) = builder.assemble();
    let mut lighting = lighting::plan(scene, options, to_world);
    if let Some((centre, factor)) = builder.fitted {
        for light in &mut lighting.lights {
            light.position = centre + (light.position - centre) * factor;
            light.range *= factor;
            if let PlanLightKind::Area { width, height } = &mut light.kind {
                *width *= factor;
                *height *= factor;
            }
        }
        for camera in &mut lighting.cameras {
            camera.position = centre + (camera.position - centre) * factor;
        }
    }
    builder.warnings.append(&mut lighting.warnings);
    let size = if skeleton.is_some() {
        size.max(bounds.1 - bounds.0)
    } else {
        size
    };
    if let Some(skeleton) = &skeleton {
        let bones: HashSet<&str> = skeleton
            .bones
            .iter()
            .map(|bone| bone.name.as_str())
            .collect();
        for child in &mut root.children {
            rename_apart(child, &bones);
        }
    }
    let bones = skeleton
        .as_ref()
        .map(|skeleton| skeleton.bones.len())
        .unwrap_or(0);
    let held = |count: fn(&PlanNode) -> usize| -> usize {
        skeleton
            .iter()
            .flat_map(PlanSkeleton::held)
            .map(count)
            .sum()
    };
    let mut report = ImportReport {
        name: root.name.clone(),
        format: scene.format,
        parts: root.parts() + bones + held(PlanNode::parts),
        triangles: root.triangles() + held(PlanNode::triangles),
        faces: root.faces() + held(PlanNode::faces),
        vertices: root.vertices() + held(PlanNode::vertices),
        materials: if options.materials {
            scene.materials.len()
        } else {
            0
        },
        textures: textures.len(),
        texture_bytes: textures.iter().map(|t| t.bytes.len()).sum(),
        bones,
        animations: clips.len(),
        lights: lighting
            .lights
            .iter()
            .filter(|light| !light.from_surface)
            .count(),
        emissive_materials: scene
            .materials
            .iter()
            .filter(|material| material.emissive_average.is_some())
            .count(),
        surface_lights: lighting
            .lights
            .iter()
            .filter(|light| light.from_surface)
            .count(),
        cameras: lighting.cameras.len(),
        bounds,
        size,
        rebuilt: (builder.merged_from, builder.merged_to),
        warnings: builder.warnings,
    };
    if let Some(collision) = scene.collision.as_ref().filter(|_| options.colliders) {
        let collision_options = ImportOptions {
            materials: false,
            lights: false,
            cameras: false,
            emissive_lights: Some(false),
            environment: Some(false),
            skeleton: false,
            animations: false,
            fit: None,
            polygons: Polygons::Keep,
            ..options.clone()
        };
        let mut collision = plan(collision, &collision_options)?;
        fn mark(node: &mut PlanNode, fit: Option<(Vec3, f32)>) {
            if let Some((centre, factor)) = fit {
                node.position = centre + (node.position - centre) * factor;
            }
            if let Some(part) = &mut node.part {
                part.collision_only = true;
                part.can_collide = true;
                part.anchored = true;
                part.transparency = 1.0;
                if let Some((centre, factor)) = fit {
                    part.position = centre + (part.position - centre) * factor;
                    part.mesh.scale(Vec3::splat(factor));
                    part.size = part
                        .mesh
                        .bounds()
                        .map(|(min, max)| (max - min).max(Vec3::splat(0.001)))
                        .unwrap_or(part.size * factor);
                }
            }
            for child in &mut node.children {
                mark(child, fit);
            }
        }
        mark(&mut collision.root, builder.fitted);
        collision.root.name = "Collision".into();
        report.parts += collision.report.parts;
        report.triangles += collision.report.triangles;
        report.faces += collision.report.faces;
        report.vertices += collision.report.vertices;
        report.warnings.extend(collision.report.warnings);
        root.children.push(collision.root);
    }
    Ok(ImportPlan {
        root,
        skeleton,
        clips,
        report,
        textures,
        lights: lighting.lights,
        cameras: lighting.cameras,
        sun: lighting.sun,
        environment: lighting.environment,
    })
}

struct Surface {
    node: usize,
    name: String,
    material: Option<usize>,
    mesh: EditableMesh,
    rotation: Quat,
    translation: Vec3,
    rows: Vec<skin::Row>,
    morphs: Vec<PlanMorph>,
    held: Option<usize>,
}

impl Surface {
    fn to_world(&self) -> EditableMesh {
        let mut mesh = self.mesh.clone();
        mesh.transform(Affine3A::from_rotation_translation(
            self.rotation,
            self.translation,
        ));
        mesh
    }

    fn world_bounds(&self) -> Option<(Vec3, Vec3)> {
        let (min, max) = self.mesh.bounds()?;
        let mut bounds: Option<(Vec3, Vec3)> = None;
        for index in 0..8u8 {
            let corner = Vec3::new(
                if index & 1 == 0 { min.x } else { max.x },
                if index & 2 == 0 { min.y } else { max.y },
                if index & 4 == 0 { min.z } else { max.z },
            );
            let point = self.translation + self.rotation * corner;
            bounds = Some(match bounds {
                None => (point, point),
                Some((low, high)) => (low.min(point), high.max(point)),
            });
        }
        bounds
    }
}

struct Builder<'a> {
    scene: &'a ImportedScene,
    options: &'a ImportOptions,
    to_world: Mat4,
    up_turn: Quat,
    surfaces: Vec<Surface>,
    bones: Vec<BoneFrame>,
    rests: Vec<skin::Bone>,
    weld: f32,
    warnings: Vec<String>,
    merged_from: usize,
    merged_to: usize,
    fitted: Option<(Vec3, f32)>,
}

#[derive(Clone, Debug)]
struct BoneFrame {
    name: String,
    node: usize,
    parent: Option<usize>,
    pivot: Vec3,
    orientation: Quat,
}

impl Builder<'_> {
    fn collect(&mut self) {
        let parents = self.scene.parents();
        let flat = self.scene.flatten();
        let worlds: BTreeMap<usize, Mat4> = flat.iter().copied().collect();
        let bone_of: BTreeMap<usize, usize> = self
            .bones
            .iter()
            .enumerate()
            .map(|(slot, bone)| (bone.node, slot))
            .collect();
        for (node, local) in flat {
            let Some(mesh_index) = self.scene.nodes[node].mesh else {
                continue;
            };
            let Some(mesh) = self.scene.meshes.get(mesh_index) else {
                continue;
            };
            if let Some(skin) = self.scene.nodes[node].skin
                && self.collect_skinned(node, mesh_index, skin)
            {
                continue;
            }
            let held = std::iter::successors(Some(node), |at| parents[*at])
                .take(parents.len())
                .find_map(|at| bone_of.get(&at).copied());
            let mut local = local;
            if let Some(bone) = held {
                let rest = &self.rests[bone];
                let stands = worlds.get(&rest.node).copied().unwrap_or(rest.rest);
                if stands.determinant().abs() > 1.0e-30 {
                    local = rest.rest * stands.inverse() * local;
                }
            }
            let world = self.to_world * local;
            let (linear, rotation) = split_rotation(world);
            let rotation = rotation * self.up_turn.inverse();
            let linear = Mat3::from_quat(self.up_turn) * linear;
            let offset = world.w_axis.truncate();

            for primitive in &mesh.primitives {
                if !primitive.is_drawable() {
                    continue;
                }
                let positions: Vec<Vec3> = primitive
                    .positions
                    .iter()
                    .map(|point| linear * *point)
                    .collect();
                let mut indices = primitive.indices.clone();
                if linear.determinant() < 0.0 {
                    for triangle in indices.as_chunks_mut::<3>().0 {
                        triangle.swap(1, 2);
                    }
                }
                let normal_matrix = linear.inverse().transpose();
                let normals: Vec<_> = primitive
                    .normals
                    .iter()
                    .map(|n| (normal_matrix * *n).normalize_or(Vec3::Y))
                    .collect();
                let placed = primitive
                    .morphs
                    .iter()
                    .map(|morph| morph.deltas.iter().map(|delta| linear * *delta).collect())
                    .collect();
                let morphs = self.morphs_of(node, primitive, placed);
                let weld = self.weld_distance();
                let (mut built, sources) = polygons::welded(
                    Points {
                        positions: &positions,
                        uvs: &primitive.uvs,
                        normals: &normals,
                        colors: &primitive.colors,
                    },
                    &indices,
                    0,
                    weld,
                    |left, right| move_alike(&morphs, left, right, weld),
                );
                if built.face_count() == 0 {
                    continue;
                }
                built.smooth_angle = self.options.smooth_angle;
                if self.options.polygons == Polygons::Rebuild
                    && morphs.is_empty()
                    && primitive.uvs.is_empty()
                    && primitive.normals.is_empty()
                    && primitive.colors.is_empty()
                {
                    let before = built.face_count();
                    polygons::merge_coplanar(&mut built, self.options.coplanar_angle);
                    self.merged_from += before;
                    self.merged_to += built.face_count();
                }
                self.surfaces.push(Surface {
                    node,
                    name: mesh.name.clone(),
                    material: primitive.material,
                    mesh: built,
                    rotation,
                    translation: offset,
                    rows: Vec::new(),
                    morphs: taken_from(&morphs, &sources),
                    held,
                });
            }
        }
    }

    fn morphs_of(
        &mut self,
        node: usize,
        primitive: &Primitive,
        placed: Vec<Vec<Vec3>>,
    ) -> Vec<PlanMorph> {
        let own = &self.scene.nodes[node].morph_weights;
        let mut morphs: Vec<PlanMorph> = primitive
            .morphs
            .iter()
            .zip(placed)
            .enumerate()
            .filter(|(_, (_, deltas))| deltas.iter().any(|delta| *delta != Vec3::ZERO))
            .map(|(index, (target, mut deltas))| {
                let weight = own.get(index).copied().unwrap_or(target.weight);
                deltas.resize(primitive.positions.len(), Vec3::ZERO);
                for delta in deltas.iter_mut().filter(|delta| !delta.is_finite()) {
                    *delta = Vec3::ZERO;
                }
                PlanMorph {
                    name: target.name.clone(),
                    weight: if weight.is_finite() { weight } else { 0.0 },
                    deltas,
                }
            })
            .collect();
        if morphs.len() > MAX_MORPHS {
            morphs.truncate(MAX_MORPHS);
            let warning =
                format!("a mesh has more than {MAX_MORPHS} morph targets; the rest were left out");
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        let mut taken = HashSet::new();
        for morph in &mut morphs {
            morph.name = apart(&morph.name, |name| taken.contains(name));
            taken.insert(morph.name.clone());
        }
        morphs
    }

    fn weld_distance(&self) -> f32 {
        (self.weld * self.to_world.x_axis.length()).max(f32::MIN_POSITIVE)
    }

    fn derive_bones(&mut self) {
        if !self.options.skeleton {
            return;
        }
        let mut taken = HashSet::new();
        for bone in &self.rests {
            let placed = self.to_world * bone.rest;
            let (_, rotation) = split_rotation(placed);
            let name = apart(&bone.name, |name| taken.contains(name));
            taken.insert(name.clone());
            self.bones.push(BoneFrame {
                name,
                node: bone.node,
                parent: bone.parent,
                pivot: placed.w_axis.truncate(),
                orientation: rotation * self.up_turn.inverse(),
            });
        }
    }

    fn collect_skinned(&mut self, node: usize, mesh_index: usize, skin: usize) -> bool {
        let scene = self.scene;
        let (Some(skin), Some(mesh)) = (scene.skins.get(skin), scene.meshes.get(mesh_index)) else {
            return false;
        };
        let drawn: Vec<_> = mesh
            .primitives
            .iter()
            .filter(|primitive| primitive.is_drawable())
            .map(|primitive| (primitive, skin::posed(scene, skin, primitive, &self.rests)))
            .collect();
        if drawn.iter().all(|(_, posed)| posed.rows.is_empty()) {
            return false;
        }
        let turn = Mat3::from_quat(self.up_turn);
        let linear = turn * self.to_world.x_axis.length();
        let weld = self.weld_distance();
        for (primitive, mut posed) in drawn {
            let mut placed = std::mem::take(&mut posed.morphs);
            for delta in placed.iter_mut().flatten() {
                *delta = linear * *delta;
            }
            let morphs = self.morphs_of(node, primitive, placed);
            let positions: Vec<Vec3> = posed.positions.iter().map(|at| linear * *at).collect();
            let normals: Vec<Vec3> = posed.normals.iter().map(|normal| turn * *normal).collect();
            let mut indices = primitive.indices.clone();
            if posed.mirrored {
                for triangle in indices.as_chunks_mut::<3>().0 {
                    triangle.swap(1, 2);
                }
            }
            let rows = if self.bones.is_empty() {
                Vec::new()
            } else {
                posed.rows
            };
            for (points, indices) in split_by_bones(&indices, &rows) {
                fn of<T: Copy>(from: &[T], points: &[u32]) -> Vec<T> {
                    let at = |point: &u32| from.get(*point as usize).copied();
                    points.iter().filter_map(at).collect()
                }
                let none = skin::Row::new();
                let row = |point: u32| rows.get(points[point as usize] as usize).unwrap_or(&none);
                let (mut built, sources) = polygons::welded(
                    Points {
                        positions: &of(&positions, &points),
                        uvs: &of(&primitive.uvs, &points),
                        normals: &of(&normals, &points),
                        colors: &of(&primitive.colors, &points),
                    },
                    &indices,
                    0,
                    weld,
                    |left, right| {
                        skin::follow_alike(row(left), row(right))
                            && move_alike(
                                &morphs,
                                points[left as usize],
                                points[right as usize],
                                weld,
                            )
                    },
                );
                if built.face_count() == 0 {
                    continue;
                }
                built.smooth_angle = self.options.smooth_angle;
                let rows = if rows.is_empty() {
                    Vec::new()
                } else {
                    sources.iter().map(|source| row(*source).clone()).collect()
                };
                let sources: Vec<u32> = sources
                    .iter()
                    .map(|source| points[*source as usize])
                    .collect();
                self.surfaces.push(Surface {
                    node,
                    name: mesh.name.clone(),
                    material: primitive.material,
                    mesh: built,
                    rotation: Quat::IDENTITY,
                    translation: Vec3::ZERO,
                    rows,
                    morphs: taken_from(&morphs, &sources),
                    held: None,
                });
            }
        }
        true
    }

    fn fit(&mut self, target: f32) {
        let Some(bounds) = self.bounds() else { return };
        let longest = (bounds.1 - bounds.0).max_element();
        if longest <= f32::EPSILON {
            return;
        }
        let factor = target / longest;
        let centre = (bounds.0 + bounds.1) * 0.5;
        self.fitted = Some((centre, factor));
        for surface in &mut self.surfaces {
            surface.mesh.scale(Vec3::splat(factor));
            for delta in surface
                .morphs
                .iter_mut()
                .flat_map(|morph| &mut morph.deltas)
            {
                *delta *= factor;
            }
            surface.translation = centre + (surface.translation - centre) * factor;
        }
        for bone in &mut self.bones {
            bone.pivot = centre + (bone.pivot - centre) * factor;
        }
    }

    fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.surfaces
            .iter()
            .filter_map(Surface::world_bounds)
            .reduce(|left, right| (left.0.min(right.0), left.1.max(right.1)))
    }

    fn frame_of(&self, world: Mat4) -> (Vec3, Quat) {
        let placed = self.to_world * world;
        let (_, rotation) = split_rotation(placed);
        let mut pivot = placed.w_axis.truncate();
        if let Some((centre, factor)) = self.fitted {
            pivot = centre + (pivot - centre) * factor;
        }
        (pivot, rotation * self.up_turn.inverse())
    }

    fn clips(&mut self) -> Vec<PlanClip> {
        let scene = self.scene;
        let mut clips = Vec::new();
        let keep_position = self.bounds().map_or(KEEP_POSITION, |(min, max)| {
            ((max - min).max_element() * KEEP_OF_SIZE).min(KEEP_POSITION)
        });
        let rest: Vec<(Vec3, Quat, Vec3)> = scene
            .nodes
            .iter()
            .map(|node| {
                let (scale, rotation, translation) = node.transform.to_scale_rotation_translation();
                (translation, rotation, scale)
            })
            .collect();
        let parents = scene.parents();
        let order: Vec<usize> = scene
            .flatten()
            .into_iter()
            .map(|(index, _)| index)
            .collect();
        let rest_frames: Vec<(Vec3, Quat)> = self
            .bones
            .iter()
            .map(|bone| (bone.pivot, bone.orientation))
            .collect();
        let world_scales = |local: &[(Vec3, Quat, Vec3)]| {
            let mut world = vec![Mat4::IDENTITY; scene.nodes.len()];
            for &index in &order {
                let (translation, rotation, scale) = local[index];
                let own = Mat4::from_scale_rotation_translation(scale, rotation, translation);
                world[index] = match parents[index] {
                    Some(parent) => world[parent] * own,
                    None => own,
                };
            }
            world
        };
        let rest_scales: Vec<Vec3> = {
            let world = world_scales(&rest);
            self.bones
                .iter()
                .map(|bone| world[bone.node].to_scale_rotation_translation().0.abs())
                .collect()
        };
        for animation in &scene.animations {
            let length = animation.length().max(0.0);
            let frames = ((length * CLIP_RATE).ceil() as usize).max(1);
            let times: Vec<f32> = (0..=frames)
                .map(|frame| (frame as f32 / CLIP_RATE).min(length))
                .collect();
            let mut sampled: Vec<Vec<(Vec3, Quat)>> = Vec::with_capacity(times.len());
            let mut stretches: Vec<Vec<Vec3>> = Vec::with_capacity(times.len());
            for &time in &times {
                let mut local = rest.clone();
                for channel in &animation.channels {
                    let Some(slot) = local.get_mut(channel.node) else {
                        continue;
                    };
                    let value = channel.sample(time);
                    match channel.path {
                        ChannelPath::Translation => {
                            slot.0 = Vec3::new(value[0], value[1], value[2])
                        }
                        ChannelPath::Rotation => slot.1 = Quat::from_array(value),
                        ChannelPath::Scale => slot.2 = Vec3::new(value[0], value[1], value[2]),
                    }
                }
                let world = world_scales(&local);
                stretches.push(
                    self.bones
                        .iter()
                        .zip(&rest_scales)
                        .map(|(bone, rest)| {
                            let now = world[bone.node].to_scale_rotation_translation().0.abs();
                            now / rest.max(Vec3::splat(1.0e-6))
                        })
                        .collect(),
                );
                let now: Vec<(Vec3, Quat)> = self
                    .bones
                    .iter()
                    .map(|bone| self.frame_of(world[bone.node]))
                    .collect();
                let joints = self
                    .bones
                    .iter()
                    .enumerate()
                    .map(|(index, bone)| {
                        let base = match bone.parent {
                            Some(parent) => rigid_mul(
                                rigid_mul(now[parent], rigid_inverse(rest_frames[parent])),
                                rest_frames[index],
                            ),
                            None => rest_frames[index],
                        };
                        rigid_mul(rigid_inverse(base), now[index])
                    })
                    .collect();
                sampled.push(joints);
            }
            let stretched = |bone: usize| {
                stretches
                    .iter()
                    .any(|frame| (frame[bone] - Vec3::ONE).abs().max_element() > KEEP_STRETCH)
            };
            let moving: Vec<usize> = (0..self.bones.len())
                .filter(|bone| {
                    stretched(*bone)
                        || sampled.iter().any(|frame| {
                            let (position, rotation) = frame[*bone];
                            position.length() > keep_position
                                || rotation.angle_between(Quat::IDENTITY) > KEEP_ANGLE
                        })
                })
                .collect();
            if moving.is_empty() {
                continue;
            }
            let keep = reduce(&sampled, &stretches, &times, &moving, keep_position);
            let tracks = moving
                .iter()
                .map(|&bone| PlanTrack {
                    bone,
                    keys: keep.iter().map(|&frame| sampled[frame][bone]).collect(),
                    scales: if stretched(bone) {
                        keep.iter().map(|&frame| stretches[frame][bone]).collect()
                    } else {
                        Vec::new()
                    },
                })
                .collect();
            clips.push(PlanClip {
                name: animation.name.clone(),
                length,
                times: keep.iter().map(|&frame| times[frame]).collect(),
                tracks,
            });
        }
        clips
    }

    fn assemble_skeleton(&mut self) -> Option<PlanSkeleton> {
        if self.bones.is_empty() {
            return None;
        }
        let names: HashSet<&str> = self.bones.iter().map(|bone| bone.name.as_str()).collect();
        let (hung, rest): (Vec<Surface>, Vec<Surface>) = std::mem::take(&mut self.surfaces)
            .into_iter()
            .partition(|surface| surface.held.is_some());
        self.surfaces = rest;
        let mut pieces: BTreeMap<(usize, usize), Vec<Surface>> = BTreeMap::new();
        for surface in hung {
            if let Some(bone) = surface.held {
                pieces
                    .entry((bone, surface.node))
                    .or_default()
                    .push(surface);
            }
        }
        let mut held: Vec<Vec<PlanNode>> = vec![Vec::new(); self.bones.len()];
        for ((bone, node), surfaces) in pieces {
            let frame = (surfaces[0].translation, surfaces[0].rotation);
            let name = [
                self.scene.nodes[node].name.trim(),
                surfaces[0].name.trim(),
                "Mesh",
            ]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default()
            .to_owned();
            let mut leaves: Vec<PlanNode> = surfaces
                .into_iter()
                .map(|surface| {
                    let mut leaf = self.leaf_of(surface);
                    if let Some(part) = &mut leaf.part {
                        part.anchored = true;
                    }
                    leaf
                })
                .collect();
            let joint = self.bones[bone].pivot;
            if leaves
                .iter()
                .filter_map(|leaf| leaf.part.as_ref())
                .any(|part| loses_pivot(part, frame.0, joint))
            {
                let mut group = PlanNode::group(name, frame);
                group.children = leaves;
                leaves = vec![group];
            } else {
                for leaf in &mut leaves {
                    leaf.name.clone_from(&name);
                }
            }
            for piece in &mut leaves {
                rename_apart(piece, &names);
            }
            held[bone].append(&mut leaves);
        }

        let boxes = self.bone_boxes();
        let bones: Vec<PlanBone> = self
            .bones
            .iter()
            .enumerate()
            .map(|(index, frame)| {
                let (position, rotation, size) = match boxes[index] {
                    Some((min, max)) => (
                        frame.pivot + frame.orientation * ((min + max) * 0.5),
                        frame.orientation,
                        (max - min).max(Vec3::splat(0.001)),
                    ),
                    None => self.marker_box(index),
                };
                PlanBone {
                    name: frame.name.clone(),
                    parent: frame.parent,
                    pivot: frame.pivot,
                    orientation: frame.orientation,
                    position,
                    rotation,
                    size,
                    marker: boxes[index].is_none(),
                    anchored: self.options.anchored,
                    can_collide: boxes[index].is_some()
                        && self.scene.collision.is_none()
                        && self.options.colliders,
                    held: std::mem::take(&mut held[index]),
                }
            })
            .collect();
        let root = bones
            .iter()
            .position(|bone| bone.parent.is_none())
            .unwrap_or(0);
        Some(PlanSkeleton {
            name: self
                .scene
                .skins
                .iter()
                .map(|skin| skin.name.clone())
                .find(|name| !name.is_empty())
                .unwrap_or_else(|| "Skeleton".to_owned()),
            bones,
            root,
        })
    }

    fn bone_boxes(&self) -> Vec<Option<(Vec3, Vec3)>> {
        let mut boxes: Vec<Option<(Vec3, Vec3)>> = vec![None; self.bones.len()];
        for surface in &self.surfaces {
            for (point, row) in surface.mesh.positions.iter().zip(&surface.rows) {
                let heaviest = row
                    .iter()
                    .copied()
                    .reduce(|best, next| if next.1 > best.1 { next } else { best });
                let Some((bone, _)) = heaviest else {
                    continue;
                };
                let frame = &self.bones[bone];
                let world = surface.translation + surface.rotation * *point;
                let at = frame.orientation.inverse() * (world - frame.pivot);
                let (min, max) = boxes[bone].unwrap_or((at, at));
                boxes[bone] = Some((min.min(at), max.max(at)));
            }
        }
        boxes
    }

    fn marker_box(&self, index: usize) -> (Vec3, Quat, Vec3) {
        let frame = &self.bones[index];
        let here = frame.pivot;
        let children: Vec<Vec3> = self
            .bones
            .iter()
            .filter(|bone| bone.parent == Some(index))
            .map(|bone| bone.pivot)
            .collect();
        let toward = if children.is_empty() {
            Vec3::ZERO
        } else {
            children.iter().copied().sum::<Vec3>() / children.len() as f32 - here
        };
        let length = toward.length();
        let reach = match frame.parent {
            Some(parent) if length <= f32::EPSILON => self.bones[parent].pivot.distance(here),
            _ => length,
        };
        let thickness = (reach * 0.2).clamp(0.005, 0.2);
        if length <= thickness {
            (here, frame.orientation, Vec3::splat(thickness))
        } else {
            (
                here + toward * 0.5,
                Quat::from_rotation_arc(Vec3::Y, toward / length),
                Vec3::new(thickness, length, thickness),
            )
        }
    }

    fn assemble(&mut self) -> (PlanNode, Vec3) {
        let size = self
            .bounds()
            .map(|(min, max)| max - min)
            .unwrap_or(Vec3::ZERO);
        let root = match self.options.grouping {
            Grouping::Single => self.assemble_single(),
            Grouping::ByMaterial => self.assemble_by_material(),
            Grouping::Faithful => self.assemble_faithful(),
        };
        (root, size)
    }

    fn assemble_single(&mut self) -> PlanNode {
        if self.surfaces.is_empty() {
            return self.top(Vec::new());
        }
        if self.options.materials
            && self
                .surfaces
                .iter()
                .map(|s| s.material)
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 1
            || self.bones_followed() > MAX_SKIN_BONES
            || self.morph_names().len() > MAX_MORPHS
        {
            self.warnings.push("single grouping keeps separate material parts inside one model so every surface retains its material".into());
            return self.assemble_by_material();
        }
        let mut combined = Merged::new(self.options.smooth_angle);
        for surface in &self.surfaces {
            combined.append(surface);
        }
        let material = self.surfaces.first().and_then(|s| s.material);
        let part = self.finish_part(
            combined.mesh,
            combined.rows,
            combined.morphs,
            Quat::IDENTITY,
            Vec3::ZERO,
            material,
        );
        self.top(vec![PlanNode::leaf(self.scene.name.clone(), part)])
    }

    fn origin(&self) -> (Vec3, Quat) {
        (self.frame_of(Mat4::IDENTITY).0, Quat::IDENTITY)
    }

    fn top(&self, mut made: Vec<PlanNode>) -> PlanNode {
        let origin = self.origin();
        if let [only] = &mut made[..]
            && only.part.is_none()
            && only.position.distance(origin.0) <= only.longest() * SAME_PLACE
        {
            (only.position, only.rotation) = origin;
            return made.remove(0);
        }
        let name = match &made[..] {
            [only] => only.name.clone(),
            _ => self.scene.name.clone(),
        };
        let mut root = PlanNode::group(name, origin);
        root.children = made;
        root
    }

    fn leaf_of(&self, surface: Surface) -> PlanNode {
        let (name, _) = self.material_of(surface.material);
        let part = self.finish_part(
            surface.mesh,
            surface.rows,
            surface.morphs,
            surface.rotation,
            surface.translation,
            surface.material,
        );
        PlanNode::leaf(name, part)
    }

    fn assemble_by_material(&mut self) -> PlanNode {
        let mut merged: Vec<(Option<usize>, Merged)> = Vec::new();
        for surface in &self.surfaces {
            let slot = merged
                .iter()
                .position(|(material, mesh)| *material == surface.material && mesh.takes(surface));
            let slot = slot.unwrap_or_else(|| {
                merged.push((surface.material, Merged::new(self.options.smooth_angle)));
                merged.len() - 1
            });
            merged[slot].1.append(surface);
        }

        let mut parts = Vec::with_capacity(merged.len());
        for (material, merged) in merged {
            let Merged {
                mesh, rows, morphs, ..
            } = merged;
            let (name, _) = self.material_of(material);
            let part = self.finish_part(mesh, rows, morphs, Quat::IDENTITY, Vec3::ZERO, material);
            parts.push(PlanNode::leaf(name, part));
        }
        if let [only] = &mut parts[..] {
            only.name.clone_from(&self.scene.name);
        }
        self.top(parts)
    }

    fn assemble_faithful(&mut self) -> PlanNode {
        let mut wanted = vec![false; self.scene.nodes.len()];
        for surface in &self.surfaces {
            wanted[surface.node] = true;
        }
        let parents = self.scene.parents();
        for index in 0..self.scene.nodes.len() {
            if !wanted[index] {
                continue;
            }
            let mut at = parents[index];
            while let Some(parent) = at {
                if wanted[parent] {
                    break;
                }
                wanted[parent] = true;
                at = parents[parent];
            }
        }

        let mut surfaces_by_node: Vec<Vec<Surface>> = Vec::new();
        surfaces_by_node.resize_with(self.scene.nodes.len(), Vec::new);
        for surface in std::mem::take(&mut self.surfaces) {
            surfaces_by_node[surface.node].push(surface);
        }
        let mut built: Vec<Option<PlanNode>> = vec![None; self.scene.nodes.len()];
        let order = self.scene.flatten();
        let mut frames = vec![self.origin(); self.scene.nodes.len()];
        for (index, world) in &order {
            frames[*index] = self.frame_of(*world);
        }
        for index in order.iter().rev().map(|(index, _)| *index) {
            if !wanted[index] {
                continue;
            }
            let node = &self.scene.nodes[index];
            let mut here = PlanNode::group(node.name.clone(), frames[index]);
            for child in &node.children {
                if let Some(child) = built.get_mut(*child).and_then(Option::take) {
                    here.children.push(child);
                }
            }

            let surfaces = std::mem::take(&mut surfaces_by_node[index]);
            if here.name.is_empty()
                && let Some(first) = surfaces.first()
            {
                here.name.clone_from(&first.name);
            }
            let mut leaves: Vec<PlanNode> = surfaces
                .into_iter()
                .map(|surface| self.leaf_of(surface))
                .collect();
            if let ([leaf], true) = (&mut leaves[..], here.children.is_empty()) {
                if here.name.is_empty() {
                    here.name.clone_from(&leaf.name);
                }
                let above = parents[index].map_or(self.origin(), |parent| frames[parent]);
                let kept = node.skin.is_none()
                    && leaf
                        .part
                        .as_ref()
                        .is_some_and(|part| loses_pivot(part, here.position, above.0));
                if !kept {
                    leaf.name.clone_from(&here.name);
                    built[index] = leaves.pop();
                    continue;
                }
            }
            leaves.append(&mut here.children);
            here.children = leaves;
            if here.name.is_empty() {
                here.name = self.scene.name.clone();
            }
            built[index] = Some(here);
        }

        let mut roots: Vec<PlanNode> = self
            .scene
            .roots
            .iter()
            .filter_map(|index| built.get_mut(*index).and_then(Option::take))
            .collect();
        roots.extend(built.into_iter().flatten());
        self.top(roots)
    }

    fn material_of(&self, index: Option<usize>) -> (String, [f32; 4]) {
        let default = ("Mesh".to_owned(), [1.0, 1.0, 1.0, 1.0]);
        if !self.options.materials {
            return default;
        }
        let Some(material) = index.and_then(|index| self.scene.materials.get(index)) else {
            return default;
        };
        let name = if material.name.is_empty() {
            "Mesh".to_owned()
        } else {
            material.name.clone()
        };
        (name, material.part_color())
    }

    fn finish_part(
        &self,
        mut mesh: EditableMesh,
        rows: Vec<skin::Row>,
        morphs: Vec<PlanMorph>,
        rotation: Quat,
        translation: Vec3,
        material: Option<usize>,
    ) -> PlanPart {
        let surface = material
            .filter(|_| self.options.materials)
            .and_then(|index| self.scene.materials.get(index))
            .cloned();
        let colour = surface.as_ref().map_or([1.0; 4], |m| m.part_color());
        let (min, max) = mesh.bounds().unwrap_or((Vec3::ZERO, Vec3::ZERO));
        let centre = (min + max) * 0.5;
        mesh.translate(-centre);
        mesh.smooth_angle = self.options.smooth_angle;
        PlanPart {
            mesh,
            position: translation + rotation * centre,
            rotation,
            size: (max - min).max(Vec3::splat(0.001)),
            color: [colour[0], colour[1], colour[2]],
            transparency: if surface
                .as_ref()
                .is_some_and(|m| m.alpha_mode == 1 || m.alpha_mode == 2)
            {
                0.0
            } else {
                (1.0 - colour[3]).clamp(0.0, 1.0)
            },
            anchored: self.options.anchored,
            material: surface.as_ref().map(|m| m.name.clone()),
            surface,
            collision_only: false,
            can_collide: rows.is_empty()
                && self.scene.collision.is_none()
                && self.options.colliders,
            skin: skin_of(rows),
            morphs,
        }
    }

    fn morph_names(&self) -> BTreeSet<&str> {
        self.surfaces
            .iter()
            .flat_map(|surface| &surface.morphs)
            .map(|morph| morph.name.as_str())
            .collect()
    }

    fn bones_followed(&self) -> usize {
        self.surfaces
            .iter()
            .flat_map(|surface| surface.rows.iter().flatten())
            .map(|(bone, _)| *bone)
            .collect::<BTreeSet<_>>()
            .len()
    }
}

struct Merged {
    mesh: EditableMesh,
    rows: Vec<skin::Row>,
    bones: BTreeSet<usize>,
    morphs: Vec<PlanMorph>,
}

impl Merged {
    fn new(smooth_angle: f32) -> Self {
        let mut mesh = EditableMesh::new();
        mesh.smooth_angle = smooth_angle;
        Self {
            mesh,
            rows: Vec::new(),
            bones: BTreeSet::new(),
            morphs: Vec::new(),
        }
    }

    fn takes(&self, surface: &Surface) -> bool {
        if self.mesh.positions.is_empty() {
            return true;
        }
        let mut bones = self.bones.clone();
        bones.extend(surface.rows.iter().flatten().map(|(bone, _)| *bone));
        let new = surface
            .morphs
            .iter()
            .filter(|morph| !self.morphs.iter().any(|held| held.name == morph.name))
            .count();
        self.rows.is_empty() == surface.rows.is_empty()
            && bones.len() <= MAX_SKIN_BONES
            && self.morphs.len() + new <= MAX_MORPHS
    }

    fn append(&mut self, surface: &Surface) {
        if !surface.rows.is_empty() {
            self.rows
                .resize(self.mesh.positions.len(), skin::Row::new());
            self.rows.extend(surface.rows.iter().cloned());
            self.bones
                .extend(surface.rows.iter().flatten().map(|(bone, _)| *bone));
        }
        let before = self.mesh.positions.len();
        for morph in &surface.morphs {
            let turned = morph.deltas.iter().map(|delta| surface.rotation * *delta);
            let held = match self.morphs.iter().position(|held| held.name == morph.name) {
                Some(held) => &mut self.morphs[held],
                None => self.morphs.push_mut(PlanMorph {
                    name: morph.name.clone(),
                    weight: morph.weight,
                    deltas: Vec::new(),
                }),
            };
            held.deltas.resize(before, Vec3::ZERO);
            held.deltas.extend(turned);
        }
        self.mesh.append(&surface.to_world());
        for morph in &mut self.morphs {
            morph.deltas.resize(self.mesh.positions.len(), Vec3::ZERO);
        }
    }
}

/// Whether every morph target moves two points to within `weld` of the same.
/// Lips that touch at rest do not, and must come apart.
fn move_alike(morphs: &[PlanMorph], left: u32, right: u32, weld: f32) -> bool {
    morphs.iter().all(|morph| {
        let [left, right] = [left, right].map(|point| morph.deltas[point as usize]);
        left.distance_squared(right) <= weld * weld
    })
}

fn taken_from(morphs: &[PlanMorph], sources: &[u32]) -> Vec<PlanMorph> {
    morphs
        .iter()
        .map(|morph| PlanMorph {
            name: morph.name.clone(),
            weight: morph.weight,
            deltas: sources
                .iter()
                .map(|source| morph.deltas[*source as usize])
                .collect(),
        })
        .collect()
}

fn skin_of(rows: Vec<skin::Row>) -> Option<PlanSkin> {
    let bones: Vec<usize> = rows
        .iter()
        .flatten()
        .map(|(bone, _)| *bone)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_SKIN_BONES)
        .collect();
    if bones.is_empty() {
        return None;
    }
    let weights = rows
        .into_iter()
        .map(|row| {
            row.into_iter()
                .filter_map(|(bone, weight)| {
                    Some((u8::try_from(bones.binary_search(&bone).ok()?).ok()?, weight))
                })
                .collect()
        })
        .collect();
    Some(PlanSkin { bones, weights })
}

fn split_by_bones(indices: &[u32], rows: &[skin::Row]) -> Vec<(Vec<u32>, Vec<u32>)> {
    let mut pieces: Vec<(BTreeSet<usize>, Vec<u32>)> = vec![Default::default()];
    for triangle in indices.as_chunks::<3>().0 {
        let bones: BTreeSet<usize> = triangle
            .iter()
            .filter_map(|point| rows.get(*point as usize))
            .flatten()
            .map(|(bone, _)| *bone)
            .collect();
        let room =
            |held: &BTreeSet<usize>| held.len() + bones.difference(held).count() <= MAX_SKIN_BONES;
        let slot = pieces
            .iter()
            .position(|(held, _)| room(held))
            .unwrap_or_else(|| {
                pieces.push(Default::default());
                pieces.len() - 1
            });
        pieces[slot].0.extend(bones);
        pieces[slot].1.extend_from_slice(triangle);
    }
    pieces
        .into_iter()
        .map(|(_, indices)| compact(&indices))
        .collect()
}

const SAME_PLACE: f32 = 1.0e-3;

fn loses_pivot(part: &PlanPart, pivot: Vec3, above: Vec3) -> bool {
    let near = part.size.max_element() * SAME_PLACE;
    part.anchored && part.position.distance(pivot) > near && above.distance(pivot) > near
}

fn apart(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_owned();
    }
    (2..)
        .map(|count| format!("{name} {count}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

fn rename_apart(node: &mut PlanNode, bones: &HashSet<&str>) {
    if bones.contains(node.name.as_str()) {
        node.name = apart(&format!("{} Mesh", node.name), |name| bones.contains(name));
    }
    for child in &mut node.children {
        rename_apart(child, bones);
    }
}

fn weld_for(scene: &ImportedScene) -> f32 {
    const OF_SIZE: f32 = 1.0e-5;
    let mut bounds: Option<(Vec3, Vec3)> = None;
    for (node, world) in scene.flatten() {
        let Some(mesh) = scene.nodes[node]
            .mesh
            .and_then(|mesh| scene.meshes.get(mesh))
        else {
            continue;
        };
        for point in mesh.primitives.iter().flat_map(|p| &p.positions) {
            let point = world.transform_point3(*point);
            let (min, max) = bounds.unwrap_or((point, point));
            bounds = Some((min.min(point), max.max(point)));
        }
    }
    let longest = bounds.map_or(0.0, |(min, max)| (max - min).max_element());
    (longest * OF_SIZE).min(EPSILON)
}

fn compact(indices: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let mut slots: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut points = Vec::new();
    let renumbered = indices
        .iter()
        .map(|index| {
            *slots.entry(*index).or_insert_with(|| {
                points.push(*index);
                points.len() as u32 - 1
            })
        })
        .collect();
    (points, renumbered)
}

fn rigid_mul(a: (Vec3, Quat), b: (Vec3, Quat)) -> (Vec3, Quat) {
    (a.0 + a.1 * b.0, (a.1 * b.1).normalize())
}

fn rigid_inverse(a: (Vec3, Quat)) -> (Vec3, Quat) {
    let rotation = a.1.inverse();
    (rotation * -a.0, rotation)
}

fn reduce(
    sampled: &[Vec<(Vec3, Quat)>],
    stretches: &[Vec<Vec3>],
    times: &[f32],
    moving: &[usize],
    keep_position: f32,
) -> Vec<usize> {
    let count = sampled.len();
    if count <= 2 {
        return (0..count).collect();
    }
    let fits = |from: usize, to: usize| -> bool {
        let span = (times[to] - times[from]).max(f32::EPSILON);
        (from + 1..to).all(|between| {
            let alpha = (times[between] - times[from]) / span;
            moving.iter().all(|&bone| {
                let (p0, r0) = sampled[from][bone];
                let (p1, r1) = sampled[to][bone];
                let (p, r) = sampled[between][bone];
                let r1 = if r0.dot(r1) < 0.0 { -r1 } else { r1 };
                let (s0, s1, s) = (
                    stretches[from][bone],
                    stretches[to][bone],
                    stretches[between][bone],
                );
                p0.lerp(p1, alpha).distance(p) <= keep_position
                    && r0.slerp(r1, alpha).angle_between(r) <= KEEP_ANGLE
                    && (s0.lerp(s1, alpha) - s).abs().max_element() <= KEEP_STRETCH
            })
        })
    };
    let mut keep = vec![0];
    let mut anchor = 0;
    for next in 2..count {
        if !fits(anchor, next) {
            anchor = next - 1;
            keep.push(anchor);
        }
    }
    keep.push(count - 1);
    keep
}

fn split_rotation(world: Mat4) -> (Mat3, Quat) {
    let basis = Mat3::from_cols(
        world.x_axis.truncate(),
        world.y_axis.truncate(),
        world.z_axis.truncate(),
    );
    let x = basis.x_axis;
    if x.length_squared() < f32::EPSILON {
        return (basis, Quat::IDENTITY);
    }
    let x = x.normalize();
    let y = basis.y_axis - x * x.dot(basis.y_axis);
    if y.length_squared() < f32::EPSILON {
        return (basis, Quat::IDENTITY);
    }
    let y = y.normalize();
    let z = x.cross(y);
    let rotation = Mat3::from_cols(x, y, z);
    if basis.determinant() < 0.0 {
        let quat = Quat::from_mat3(&rotation);
        return (rotation.transpose() * basis, quat);
    }
    let quat = Quat::from_mat3(&rotation);
    (rotation.transpose() * basis, quat)
}

#[cfg(test)]
mod tests;
