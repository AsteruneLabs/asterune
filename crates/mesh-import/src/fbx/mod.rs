mod animation;
mod deform;
mod document;
mod geometry;
mod material;
#[cfg(test)]
mod tests;
mod transform;
mod tree;

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use glam::{DMat4, DVec3, Mat4, Vec3};
use rayon::prelude::*;

use self::document::{Document, Object};
use self::tree::Prop;
use crate::plan::CLIP_RATE;
use crate::scene::{
    ChannelPath, ImportedAnimation, ImportedCamera, ImportedChannel, ImportedLight, ImportedMesh,
    ImportedMorph, ImportedNode, ImportedScene, ImportedSkin, Interpolation, LightKind, Primitive,
    SourceFormat, vertex_colors,
};

const LONGEST: f64 = 3600.0;

pub fn is_fbx(bytes: &[u8]) -> bool {
    tree::is_binary(bytes) || tree::is_ascii(bytes)
}

pub fn read(bytes: &[u8], base: Option<&Path>, name: &str) -> Result<ImportedScene> {
    let nodes = if tree::is_binary(bytes) {
        tree::parse_binary(bytes)?.1
    } else if tree::is_ascii(bytes) {
        let text = std::str::from_utf8(bytes).context("this ASCII FBX is not UTF-8 text")?;
        tree::parse_ascii(text)?
    } else {
        bail!("this is not an FBX file");
    };
    let document = Document::new(&nodes);
    let mut scene = ImportedScene::new(name, SourceFormat::Fbx);
    let settings = document.settings();
    scene.unit_scale = (settings.f64_or("UnitScaleFactor", 1.0) / 100.0) as f32;
    let axes = axis_conversion(&settings);

    let models: Vec<&Object<'_, '_>> = document
        .order
        .iter()
        .filter_map(|id| document.object(*id))
        .filter(|object| object.class == "Model")
        .collect();
    let index_of: HashMap<i64, usize> = models
        .iter()
        .enumerate()
        .map(|(index, model)| (model.id, index))
        .collect();
    let mut parents: Vec<Option<usize>> = vec![None; models.len()];
    let mut geometric: Vec<DMat4> = Vec::with_capacity(models.len());
    let mut local = Vec::with_capacity(models.len());
    for (index, model) in models.iter().enumerate() {
        let props = document.properties(model);
        geometric.push(transform::geometric(&props));
        local.push(transform::local(
            &props,
            &animated_start(&document, model.id),
        ));
        scene.nodes.push(ImportedNode {
            name: model.name.to_owned(),
            ..Default::default()
        });
        parents[index] = document
            .parents_of(model.id)
            .find_map(|(_, parent)| index_of.get(&parent.id).copied())
            .filter(|parent| *parent != index);
    }
    for (index, parent) in parents.iter().enumerate() {
        match parent {
            Some(parent) => scene.nodes[*parent].children.push(index),
            None => {
                scene.roots.push(index);
            }
        }
    }

    let mut order = scene.roots.clone();
    let mut next = 0;
    while let Some(index) = order.get(next).copied() {
        order.extend(scene.nodes[index].children.iter().copied());
        next += 1;
    }
    if order.len() != models.len() {
        bail!("the FBX model hierarchy contains a cycle");
    }
    let hierarchy = Hierarchy {
        parents,
        order,
        axes: axes.as_dmat4(),
    };
    let mut placed = hierarchy.settle(&local);
    if let Some(index) = placed.iter().position(|matrix| !matrix.is_finite()) {
        bail!(
            "'{}' has a non-finite or singular inherited transform",
            models[index].name
        );
    }

    let mut material_index: HashMap<i64, usize> = HashMap::new();
    let mut material_objects = Vec::new();
    for model in &models {
        for (_, child) in document.children_of(model.id) {
            if child.class == "Material" && !material_index.contains_key(&child.id) {
                material_index.insert(child.id, material_objects.len());
                material_objects.push(child);
            }
        }
    }
    let read_materials = material::read_all(&document, &material_objects, base);
    for warning in read_materials.warnings {
        scene.warn(warning);
    }
    scene.materials = read_materials.materials;
    crate::texture::resolve_emissive_averages(&mut scene.materials);

    struct MeshJob<'d, 'a> {
        geometry: &'d tree::Node<'a>,
        skin: Option<usize>,
        shapes: usize,
        name: String,
        bake: DMat4,
        uv_sets: Vec<Option<String>>,
        materials: Vec<usize>,
    }
    let mut jobs: Vec<MeshJob<'_, '_>> = Vec::new();
    let mut job_of: HashMap<(i64, Vec<usize>, [u64; 16]), usize> = HashMap::new();
    let mut node_job: Vec<Option<usize>> = vec![None; models.len()];
    let mut skins: Vec<deform::Skin> = Vec::new();
    let mut shapes: Vec<Vec<deform::Shape>> = Vec::new();
    let mut bent_by: HashMap<i64, (Option<usize>, usize)> = HashMap::new();
    for (index, model) in models.iter().enumerate() {
        let mut geometry = None;
        let mut materials = Vec::new();
        for (_, child) in document.children_of(model.id) {
            match child.class {
                "Geometry" if child.kind == "Mesh" => geometry = geometry.or(Some(child)),
                "Material" => materials.extend(material_index.get(&child.id).copied()),
                _ => {}
            }
        }
        let Some(geometry) = geometry else {
            continue;
        };
        let (skin, bent) = match bent_by.get(&geometry.id) {
            Some(bent) => *bent,
            None => {
                let skin = deform::skin(&document, geometry.id)?.map(|skin| {
                    skins.push(skin);
                    skins.len() - 1
                });
                shapes.push(deform::shapes(&document, geometry.id)?);
                let bent = (skin, shapes.len() - 1);
                bent_by.insert(geometry.id, bent);
                bent
            }
        };
        scene.nodes[index].skin = skin;
        let bake = geometric[index];
        let key = (
            geometry.id,
            materials.clone(),
            bake.to_cols_array().map(f64::to_bits),
        );
        let job = *job_of.entry(key).or_insert_with(|| {
            let uv_sets = materials
                .iter()
                .map(|material| read_materials.uv_sets.get(*material).cloned().flatten())
                .collect();
            jobs.push(MeshJob {
                geometry: geometry.node,
                skin,
                shapes: bent,
                name: model.name.to_owned(),
                bake,
                uv_sets,
                materials: materials.clone(),
            });
            jobs.len() - 1
        });
        node_job[index] = Some(job);
    }
    let scene_materials = &scene.materials;
    let meshes: Vec<Result<(ImportedMesh, bool)>> = jobs
        .par_iter()
        .map(|job| {
            let read = geometry::read(job.geometry, job.bake, &job.uv_sets)
                .with_context(|| format!("reading the mesh of '{}'", job.name))?;
            let skin = job.skin.map(|skin| &skins[skin]);
            let primitives = read
                .surfaces
                .into_iter()
                .map(|surface| {
                    let material = job.materials.get(surface.slot).or(job.materials.first());
                    let material = material.copied();
                    let blends = material.is_some_and(|at| scene_materials[at].alpha_mode != 1);
                    Primitive {
                        joints: rows(skin, &surface.points, |(joint, _)| joint),
                        weights: rows(skin, &surface.points, |(_, weight)| weight),
                        morphs: shapes[job.shapes]
                            .iter()
                            .map(|shape| ImportedMorph {
                                name: shape.name.clone(),
                                deltas: surface
                                    .points
                                    .iter()
                                    .map(|point| {
                                        shape.deltas.get(point).map_or(Vec3::ZERO, |delta| {
                                            job.bake.transform_vector3(*delta).as_vec3()
                                        })
                                    })
                                    .collect(),
                                weight: shape.weight,
                            })
                            .collect(),
                        positions: surface.positions,
                        normals: surface.normals,
                        uvs: surface.uvs,
                        colors: vertex_colors(surface.colors.into_iter(), !blends),
                        indices: surface.indices,
                        material,
                    }
                })
                .collect();
            Ok((
                ImportedMesh {
                    name: job.name.clone(),
                    primitives,
                },
                read.skipped_lines,
            ))
        })
        .collect();
    for mesh in meshes {
        let (mesh, lines) = mesh?;
        if lines {
            scene.warn("skipped line and point elements (only surfaces are imported)");
        }
        scene.meshes.push(mesh);
    }
    for (index, job) in node_job.iter().enumerate() {
        scene.nodes[index].mesh = *job;
    }
    if skins
        .iter()
        .any(|skin| skin.rows.values().any(|row| row.len() > 4))
    {
        scene.warn(
            "a vertex in this model is weighted to more than four bones; the four heaviest \
             were kept",
        );
    }
    scene.skins = skins
        .iter()
        .map(|skin| ImportedSkin {
            name: skin.name.clone(),
            joints: skin
                .joints
                .iter()
                .map(|joint| index_of[&joint.model])
                .collect(),
            inverse_bind: skin
                .joints
                .iter()
                .map(|joint| joint.inverse_bind.as_mat4())
                .collect(),
        })
        .collect();
    let mut bound: HashMap<usize, DMat4> = HashMap::new();
    for joint in skins.iter().flat_map(|skin| &skin.joints) {
        bound.entry(index_of[&joint.model]).or_insert(joint.bind);
    }
    if !bound.is_empty() {
        hierarchy.bind(&mut placed, &bound);
    }
    for (node, matrix) in scene.nodes.iter_mut().zip(&placed) {
        node.transform = matrix.as_mat4();
    }

    for (index, model) in models.iter().enumerate() {
        let Some(attribute) = document
            .children_of(model.id)
            .map(|(_, child)| child)
            .find(|child| child.class == "NodeAttribute")
        else {
            continue;
        };
        let props = document.properties(attribute);
        match model.kind {
            "Light" => scene.lights.push(light(model.name, index, &props)),
            "Camera" if props.int("CameraProjectionType").unwrap_or(0) == 0 => {
                scene.cameras.push(camera(model.name, index, &props))
            }
            "Camera" => scene.warn("orthographic cameras were skipped"),
            _ => {}
        }
    }

    let animated = |properties: &[&str]| {
        document
            .objects
            .values()
            .filter(|object| object.class == "AnimationCurveNode")
            .any(|curve| {
                document
                    .parents_of(curve.id)
                    .any(|(link, _)| link.property.is_some_and(|name| properties.contains(&name)))
            })
    };
    if !bound.is_empty() {
        let read = animation::takes(&document)?;
        if read.layered {
            scene.warn("an animation in this file has layers; only the first of each was read");
        }
        let props: Vec<_> = models
            .iter()
            .map(|model| document.properties(model))
            .collect();
        for take in &read.takes {
            let channels = hierarchy.channels(
                &placed,
                take.length,
                &bound,
                |index| take.moves(models[index].id),
                |index, at| transform::local(&props[index], &take.values(models[index].id, at)),
            );
            if !channels.is_empty() {
                scene.animations.push(ImportedAnimation {
                    name: take.name.clone(),
                    channels,
                });
            }
        }
    } else if animated(&[
        "Lcl Translation",
        "Lcl Rotation",
        "Lcl Scaling",
        "Visibility",
    ]) {
        scene.warn(
            "animated transforms (a camera path, moving props) were not imported; everything \
             comes in where it stands at the start",
        );
    }
    if animation::moves_shapes(&document)? {
        scene.warn("shape-key (morph target) animation was skipped");
    }
    if scene.is_empty() {
        bail!("there are no meshes in this FBX file to import");
    }
    Ok(scene)
}

fn rows<T: Copy + Default>(
    skin: Option<&deform::Skin>,
    points: &[u32],
    of: impl Fn((u16, f32)) -> T,
) -> Vec<[T; 4]> {
    let Some(skin) = skin else {
        return Vec::new();
    };
    points
        .iter()
        .map(|point| {
            let row = skin.rows.get(point).map_or(&[][..], Vec::as_slice);
            std::array::from_fn(|lane| row.get(lane).copied().map_or(T::default(), &of))
        })
        .collect()
}

struct Hierarchy {
    parents: Vec<Option<usize>>,
    order: Vec<usize>,
    axes: DMat4,
}

impl Hierarchy {
    fn settle(&self, local: &[transform::Local]) -> Vec<DMat4> {
        let identity = transform::World {
            matrix: DMat4::IDENTITY,
            rotation: glam::DQuat::IDENTITY,
        };
        let mut world = vec![identity; local.len()];
        let mut placed = vec![DMat4::IDENTITY; local.len()];
        for &index in &self.order {
            let above = self.parents[index];
            let parent = above.map_or(identity, |parent| world[parent]);
            let parent_scale = above.map_or(DVec3::ONE, |parent| local[parent].scale);
            let here = local[index].world(parent, parent_scale);
            let ordinary = parent.matrix * local[index].matrix;
            placed[index] = if above.is_none() {
                self.axes * here.matrix
            } else if local[index].inherit == 1 || ordinary.abs_diff_eq(here.matrix, 1e-9) {
                local[index].matrix
            } else {
                parent.matrix.inverse() * here.matrix
            };
            world[index] = here;
        }
        placed
    }

    fn bind(&self, placed: &mut [DMat4], bound: &HashMap<usize, DMat4>) {
        let mut world = vec![DMat4::IDENTITY; placed.len()];
        for &index in &self.order {
            let parent = self.parents[index].map_or(DMat4::IDENTITY, |parent| world[parent]);
            if let Some(bind) = bound.get(&index) {
                world[index] = self.axes * *bind;
                placed[index] = parent.inverse() * world[index];
            } else {
                world[index] = parent * placed[index];
            }
        }
    }

    fn channels(
        &self,
        placed: &[DMat4],
        length: f64,
        bones: &HashMap<usize, DMat4>,
        moves: impl Fn(usize) -> bool,
        at: impl Fn(usize, f64) -> transform::Local,
    ) -> Vec<ImportedChannel> {
        let mut carries = vec![false; placed.len()];
        for &index in self.order.iter().rev() {
            carries[index] |= bones.contains_key(&index);
            if let (true, Some(parent)) = (carries[index], self.parents[index]) {
                carries[parent] = true;
            }
        }
        let frames = (length.clamp(0.0, LONGEST) * f64::from(CLIP_RATE)).ceil() as usize;
        let times: Vec<f64> = (0..=frames)
            .map(|frame| (frame as f64 / f64::from(CLIP_RATE)).min(length))
            .collect();
        let sampled: Vec<Vec<DMat4>> = {
            let mut local: Vec<transform::Local> =
                (0..placed.len()).map(|index| at(index, 0.0)).collect();
            times
                .iter()
                .map(|time| {
                    for (index, local) in local.iter_mut().enumerate() {
                        if carries[index] && moves(index) {
                            *local = at(index, *time);
                        }
                    }
                    self.settle(&local)
                })
                .collect()
        };
        let mut channels = Vec::new();
        for (node, rest) in placed.iter().enumerate() {
            if !carries[node]
                || sampled
                    .iter()
                    .all(|frame| frame[node].abs_diff_eq(*rest, 1e-6))
            {
                continue;
            }
            let mut turned = glam::DQuat::IDENTITY;
            let keys: Vec<_> = sampled
                .iter()
                .map(|frame| {
                    let here = Some(frame[node]).filter(|matrix| matrix.is_finite());
                    let (scale, mut rotation, translation) =
                        here.unwrap_or(*rest).to_scale_rotation_translation();
                    if rotation.dot(turned) < 0.0 {
                        rotation = -rotation;
                    }
                    turned = rotation;
                    (translation, rotation, scale)
                })
                .collect();
            let mut channel = |path, values: Vec<[f32; 4]>| {
                channels.push(ImportedChannel {
                    node,
                    path,
                    interpolation: Interpolation::Linear,
                    times: times.iter().map(|time| *time as f32).collect(),
                    values,
                });
            };
            let lanes = |of: DVec3| of.as_vec3().extend(0.0).to_array();
            channel(
                ChannelPath::Translation,
                keys.iter().map(|key| lanes(key.0)).collect(),
            );
            channel(
                ChannelPath::Rotation,
                keys.iter().map(|key| key.1.as_quat().to_array()).collect(),
            );
            channel(
                ChannelPath::Scale,
                keys.iter().map(|key| lanes(key.2)).collect(),
            );
        }
        channels
    }
}

fn animated_start<'d>(document: &Document<'d, '_>, model: i64) -> HashMap<&'d str, DVec3> {
    let mut start = HashMap::new();
    for (link, node) in document.children_of(model) {
        let Some(property @ ("Lcl Translation" | "Lcl Rotation" | "Lcl Scaling")) = link.property
        else {
            continue;
        };
        if node.class != "AnimationCurveNode" {
            continue;
        }
        let props = document.properties(node);
        let default = if property == "Lcl Scaling" {
            DVec3::ONE
        } else {
            DVec3::ZERO
        };
        let default = document
            .object(model)
            .map(|model| document.properties(model).vec3_or(property, default))
            .unwrap_or(default);
        let mut value = DVec3::new(
            props.f64_or("d|X", default.x),
            props.f64_or("d|Y", default.y),
            props.f64_or("d|Z", default.z),
        );
        for (channel, curve) in document.children_of(node.id) {
            let lane = match channel.property {
                Some("d|X") => 0,
                Some("d|Y") => 1,
                Some("d|Z") => 2,
                _ => continue,
            };
            let times = curve.node.array_i64("KeyTime").unwrap_or_default();
            let values = curve.node.array_f64("KeyValueFloat").unwrap_or_default();
            let first = times
                .iter()
                .enumerate()
                .min_by_key(|(_, time)| **time)
                .and_then(|(index, _)| values.get(index))
                .or(values.first());
            if let Some(first) = first {
                value[lane] = *first;
            }
        }
        start.insert(property, value);
    }
    start
}

fn axis_conversion(settings: &document::Properties<'_, '_, '_>) -> Mat4 {
    let axis = |name: &str, sign: &str, default: i64| -> DVec3 {
        let index = settings.int(name).unwrap_or(default).clamp(0, 2) as usize;
        let sign = if settings.int(sign).unwrap_or(1) < 0 {
            -1.0
        } else {
            1.0
        };
        let mut unit = DVec3::ZERO;
        unit[index] = sign;
        unit
    };
    let right = axis("CoordAxis", "CoordAxisSign", 0);
    let up = axis("UpAxis", "UpAxisSign", 1);
    let front = axis("FrontAxis", "FrontAxisSign", 2);
    if right.dot(up) != 0.0 || right.dot(front) != 0.0 || up.dot(front) != 0.0 {
        return Mat4::IDENTITY;
    }
    let rows = glam::DMat3::from_cols(right, up, front).transpose();
    Mat4::from_mat3(rows.as_mat3())
}

fn light(name: &str, node: usize, props: &document::Properties<'_, '_, '_>) -> ImportedLight {
    let colour = props.vec3_or("Color", DVec3::ONE).max(DVec3::ZERO);
    let brightest = colour.max_element().max(1e-6);
    let intensity = if props.int("CastLightOnObject").unwrap_or(1) != 0
        && props.int("CastLight").unwrap_or(1) != 0
    {
        props.f64_or("Intensity", 100.0) / 100.0 * brightest * props.f64_or("Exposure", 0.0).exp2()
    } else {
        0.0
    };
    let kind = match props.int("LightType").unwrap_or(0) {
        1 => LightKind::Directional,
        2 => {
            let outer = props.f64_or("OuterAngle", props.f64_or("Cone angle", 45.0)) as f32;
            let inner = props.f64_or("InnerAngle", 0.0) as f32;
            LightKind::Spot {
                inner: inner.min(outer),
                outer,
            }
        }
        3 => LightKind::Area {
            width: props.f64_or("AreaLightWidth", 1.0) as f32,
            height: props.f64_or("AreaLightHeight", 1.0) as f32,
        },
        _ => LightKind::Point,
    };
    let range = (props.int("EnableFarAttenuation").unwrap_or(0) != 0)
        .then(|| props.f64("FarAttenuationEnd"))
        .flatten()
        .filter(|end| *end > 0.0)
        .map(|end| end as f32);
    ImportedLight {
        name: name.to_owned(),
        node,
        kind,
        color: (colour / brightest).as_vec3().to_array(),
        intensity: intensity as f32,
        range,
        shadows: props
            .int("CastShadow")
            .or_else(|| props.int("CastShadows"))
            .unwrap_or(1)
            != 0,
        direction: Vec3::NEG_Y,
    }
}

fn camera(name: &str, node: usize, props: &document::Properties<'_, '_, '_>) -> ImportedCamera {
    let focal = props.f64_or("FocalLength", 0.0);
    let film_height = props.f64_or("FilmHeight", 0.0);
    let fov = if focal > 0.0 && film_height > 0.0 {
        (2.0 * (film_height * 25.4 * 0.5 / focal).atan()).to_degrees()
    } else {
        props.f64_or("FieldOfViewY", props.f64_or("FieldOfView", 40.0))
    };
    ImportedCamera {
        name: name.to_owned(),
        node,
        fov: fov.clamp(1.0, 170.0) as f32,
        forward: Vec3::X,
        up: Vec3::Y,
    }
}

pub(super) fn text<'a>(node: &'a tree::Node<'_>, name: &str) -> Option<&'a str> {
    node.value(name).and_then(Prop::as_str)
}
