use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec2, Vec3};

use crate::dependency;
use crate::scene::{
    ChannelPath, ImportedAnimation, ImportedCamera, ImportedChannel, ImportedLight,
    ImportedMaterial, ImportedMesh, ImportedMorph, ImportedNode, ImportedScene, ImportedSkin,
    Interpolation, LightKind, Primitive, SourceFormat, UpAxis, vec2, vec3, vertex_colors,
};
use crate::texture::ImportedTexture;

const GLB_MAGIC: &[u8; 4] = b"glTF";

pub fn is_glb(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[..4] == GLB_MAGIC
}

pub fn read(bytes: &[u8], base: Option<&std::path::Path>, name: &str) -> Result<ImportedScene> {
    let format = if is_glb(bytes) {
        SourceFormat::Glb
    } else {
        SourceFormat::Gltf
    };

    let gltf::Gltf { document, blob } = gltf::Gltf::from_slice(bytes)
        .context("this is not a glTF file, or it is a version this build cannot read")?;
    let uris = document
        .buffers()
        .filter_map(|buffer| match buffer.source() {
            gltf::buffer::Source::Uri(uri) => Some(uri),
            gltf::buffer::Source::Bin => None,
        })
        .chain(document.images().filter_map(|image| match image.source() {
            gltf::image::Source::Uri { uri, .. } => Some(uri),
            gltf::image::Source::View { .. } => None,
        }));
    for uri in uris {
        if !dependency::uri_is_beside(uri) {
            bail!(
                "this glTF names '{uri}', which is not a file beside it; a model's buffers \
                 and images have to live with the model"
            );
        }
    }
    let buffers = read_buffers(&document, base, blob)
        .context("a buffer this glTF names could not be read")?;
    let images = read_images(&document, base, &buffers)?;

    let mut scene = ImportedScene::new(scene_name(&document, name), format);
    scene.up = UpAxis::Y;
    scene.unit_scale = 1.0;

    for sampler in document.samplers() {
        use gltf::texture::{MagFilter, MinFilter, WrappingMode};
        if sampler.wrap_s() != WrappingMode::Repeat
            || sampler.wrap_t() != WrappingMode::Repeat
            || sampler.mag_filter() == Some(MagFilter::Nearest)
            || matches!(
                sampler.min_filter(),
                Some(
                    MinFilter::Nearest
                        | MinFilter::NearestMipmapNearest
                        | MinFilter::NearestMipmapLinear
                        | MinFilter::LinearMipmapNearest
                )
            )
        {
            scene.warn("texture samplers use repeat wrapping and linear filtering; this file requests another sampler mode");
        }
    }
    read_materials(&document, &images, &mut scene);
    read_meshes(&document, &buffers, &mut scene);
    read_nodes(&document, &mut scene);
    read_skins(&document, &buffers, &mut scene);
    if scene.is_rigged() {
        read_animations(&document, &buffers, &mut scene);
    }
    note_skipped(&document, &mut scene);

    if scene.is_empty() {
        bail!("glTF contains no meshes (only cameras, lights, or empties)");
    }
    Ok(scene)
}

fn scene_name(document: &gltf::Document, fallback: &str) -> String {
    document
        .default_scene()
        .or_else(|| document.scenes().next())
        .and_then(|scene| scene.name().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn read_buffers(
    document: &gltf::Document,
    base: Option<&std::path::Path>,
    mut blob: Option<Vec<u8>>,
) -> Result<Vec<gltf::buffer::Data>> {
    document
        .buffers()
        .map(|buffer| {
            let mut bytes = match buffer.source() {
                gltf::buffer::Source::Bin => blob.take().context("the file has no binary part")?,
                gltf::buffer::Source::Uri(uri) if uri.starts_with("data:") => decode_data_uri(uri)?,
                gltf::buffer::Source::Uri(uri) => {
                    let base =
                        base.context("external buffers need the model's source directory")?;
                    let path = dependency::beside(base, &dependency::percent_decode(uri))
                        .context("invalid buffer path")?;
                    asterune_platform::fs::read(&path)
                        .with_context(|| format!("reading buffer '{uri}'"))?
                }
            };
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            if bytes.len() < buffer.length() {
                bail!(
                    "buffer {} holds {} bytes of the {} it should",
                    buffer.index(),
                    bytes.len(),
                    buffer.length()
                );
            }
            Ok(gltf::buffer::Data(bytes))
        })
        .collect()
}

fn decode_data_uri(uri: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    let (header, payload) = uri.split_once(',').context("invalid data URI")?;
    if !header.ends_with(";base64") {
        bail!("a data URI must use base64");
    }
    Ok(base64::engine::general_purpose::STANDARD.decode(payload)?)
}

fn read_images(
    document: &gltf::Document,
    base: Option<&std::path::Path>,
    buffers: &[gltf::buffer::Data],
) -> Result<Vec<ImportedTexture>> {
    document
        .images()
        .map(|image| {
            let (bytes, name) = match image.source() {
                gltf::image::Source::View { view, .. } => {
                    let data = buffers
                        .get(view.buffer().index())
                        .context("missing image buffer")?;
                    let end = view
                        .offset()
                        .checked_add(view.length())
                        .context("image buffer overflow")?;
                    let bytes = data
                        .0
                        .get(view.offset()..end)
                        .context("image extends past its buffer")?;
                    (
                        bytes.to_vec(),
                        image.name().unwrap_or("embedded image").to_owned(),
                    )
                }
                gltf::image::Source::Uri { uri, .. } => {
                    let bytes = if uri.starts_with("data:") {
                        decode_data_uri(uri).context("reading an embedded image")?
                    } else {
                        let base =
                            base.context("external textures need the model's source directory")?;
                        let path = dependency::beside(base, &dependency::percent_decode(uri))
                            .context("invalid texture path")?;
                        dependency::read(&path)
                            .with_context(|| format!("reading texture '{uri}'"))?
                    };
                    (
                        bytes,
                        image.name().map(str::to_owned).unwrap_or_else(|| {
                            if uri.starts_with("data:") {
                                format!("image {}", image.index())
                            } else {
                                uri.to_owned()
                            }
                        }),
                    )
                }
            };
            ImportedTexture::read(bytes, name)
        })
        .collect()
}

fn read_materials(
    document: &gltf::Document,
    images: &[ImportedTexture],
    scene: &mut ImportedScene,
) {
    let image = |texture: gltf::Texture<'_>| images.get(texture.source().index()).cloned();
    for material in document.materials() {
        if material
            .transmission()
            .is_some_and(|value| value.transmission_texture().is_some())
        {
            scene.warn("transmission textures are not supported; the material's uniform transmission factor is used");
        }
        let pbr = material.pbr_metallic_roughness();
        let strength = material.emissive_strength().unwrap_or(1.0);
        let out = ImportedMaterial {
            name: material.name().unwrap_or("Material").to_owned(),
            base_color: pbr.base_color_factor(),
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor(),
            emissive: material.emissive_factor().map(|v| v * strength),
            double_sided: material.double_sided(),
            alpha_mode: match material.alpha_mode() {
                gltf::material::AlphaMode::Opaque => 1,
                gltf::material::AlphaMode::Mask => 2,
                gltf::material::AlphaMode::Blend => 3,
            },
            alpha_cutoff: material.alpha_cutoff().unwrap_or(0.5),
            normal_scale: material.normal_texture().map_or(1.0, |info| info.scale()),
            occlusion_strength: material
                .occlusion_texture()
                .map_or(1.0, |info| info.strength()),
            color_texture: pbr
                .base_color_texture()
                .and_then(|info| image(info.texture())),
            normal_texture: material
                .normal_texture()
                .and_then(|info| image(info.texture())),
            metallic_roughness_texture: pbr
                .metallic_roughness_texture()
                .and_then(|info| image(info.texture())),
            occlusion_texture: material
                .occlusion_texture()
                .and_then(|info| image(info.texture())),
            emissive_texture: material
                .emissive_texture()
                .and_then(|info| image(info.texture())),
            transmission: material
                .transmission()
                .map_or(0.0, |transmission| transmission.transmission_factor()),
            ior: material.ior().unwrap_or(1.5),
            ..Default::default()
        };
        scene.materials.push(out);
    }
    crate::texture::resolve_emissive_averages(&mut scene.materials);
}

fn morph_names(mesh: &gltf::Mesh<'_>) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct Extras {
        #[serde(rename = "targetNames", default)]
        names: Vec<String>,
    }
    mesh.extras()
        .as_ref()
        .and_then(|extras| serde_json::from_str::<Extras>(extras.get()).ok())
        .map(|extras| extras.names)
        .unwrap_or_default()
}

fn read_meshes(
    document: &gltf::Document,
    buffers: &[gltf::buffer::Data],
    scene: &mut ImportedScene,
) {
    for mesh in document.meshes() {
        let name = mesh.name().unwrap_or("Mesh").to_owned();
        let morph_names = morph_names(&mesh);
        let shown = mesh.weights().unwrap_or_default();
        let mut out = ImportedMesh {
            name: name.clone(),
            primitives: Vec::new(),
        };
        for primitive in mesh.primitives() {
            if primitive.mode() != gltf::mesh::Mode::Triangles {
                match primitive.mode() {
                    gltf::mesh::Mode::TriangleStrip | gltf::mesh::Mode::TriangleFan => {}
                    _ => {
                        scene.warn(
                            "skipped point and line primitives (only triangle meshes are imported)",
                        );
                        continue;
                    }
                }
            }
            let reader =
                primitive.reader(|buffer| buffers.get(buffer.index()).map(|data| &data.0[..]));
            let Some(positions) = reader.read_positions() else {
                scene.warn(format!(
                    "'{name}' has a primitive with no positions; it was skipped"
                ));
                continue;
            };
            let positions: Vec<Vec3> = positions.map(vec3).collect();
            let normals: Vec<Vec3> = reader
                .read_normals()
                .map(|normals| normals.map(vec3).collect())
                .unwrap_or_default();
            let material = primitive.material();
            let colors = reader.read_colors(0).map_or(Vec::new(), |colors| {
                vertex_colors(
                    colors.into_rgba_f32(),
                    material.alpha_mode() == gltf::material::AlphaMode::Opaque,
                )
            });
            let base_info = material.pbr_metallic_roughness().base_color_texture();
            let transform = base_info.as_ref().and_then(|info| info.texture_transform());
            let tex_coord = transform
                .as_ref()
                .and_then(|t| t.tex_coord())
                .or_else(|| base_info.as_ref().map(|info| info.tex_coord()))
                .or_else(|| material.normal_texture().map(|info| info.tex_coord()))
                .unwrap_or(0);
            let mut uvs: Vec<Vec2> = reader
                .read_tex_coords(tex_coord)
                .map(|coords| coords.into_f32().map(vec2).collect())
                .unwrap_or_default();
            if let Some(transform) = transform {
                if material.normal_texture().is_some()
                    || material.occlusion_texture().is_some()
                    || material.emissive_texture().is_some()
                    || material
                        .pbr_metallic_roughness()
                        .metallic_roughness_texture()
                        .is_some()
                {
                    scene.warn("the base-color texture transform is shared by all maps on its surface; independent map transforms are not supported");
                }
                let (sin, cos) = transform.rotation().sin_cos();
                let scale = Vec2::from_array(transform.scale());
                let offset = Vec2::from_array(transform.offset());
                for uv in &mut uvs {
                    let p = *uv * scale;
                    *uv = offset + Vec2::new(cos * p.x - sin * p.y, sin * p.x + cos * p.y);
                }
            }
            for set in [
                material.normal_texture().map(|t| t.tex_coord()),
                material.occlusion_texture().map(|t| t.tex_coord()),
                material.emissive_texture().map(|t| t.tex_coord()),
                material
                    .pbr_metallic_roughness()
                    .metallic_roughness_texture()
                    .map(|t| t.tex_coord()),
            ]
            .into_iter()
            .flatten()
            {
                if set != tex_coord {
                    scene.warn(format!("material '{}' uses different UV sets for its maps; all maps use TEXCOORD_{tex_coord}", material.name().unwrap_or("Material")));
                }
            }
            let mut joints: Vec<[u16; 4]> = Vec::new();
            let mut weights: Vec<[f32; 4]> = Vec::new();
            let mut dropped = false;
            for set in 0.. {
                let (Some(more), Some(pull)) = (reader.read_joints(set), reader.read_weights(set))
                else {
                    break;
                };
                let (more, pull) = (more.into_u16(), pull.into_f32());
                if set == 0 {
                    joints = more.collect();
                    weights = pull.collect();
                } else {
                    for ((held, by), (joints, weights)) in
                        joints.iter_mut().zip(&mut weights).zip(more.zip(pull))
                    {
                        dropped |= keep_heaviest(held, by, joints, weights);
                    }
                }
            }
            if dropped {
                scene.warn(
                    "a vertex in this model is weighted to more than four bones; the four \
                     heaviest were kept",
                );
            }

            let raw: Vec<u32> = match reader.read_indices() {
                Some(indices) => indices.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            let indices = match primitive.mode() {
                gltf::mesh::Mode::TriangleStrip => expand_strip(&raw),
                gltf::mesh::Mode::TriangleFan => expand_fan(&raw),
                _ => raw,
            };

            let morphs = reader
                .read_morph_targets()
                .enumerate()
                .filter_map(|(index, (moved, _, _))| {
                    Some(ImportedMorph {
                        name: morph_names
                            .get(index)
                            .filter(|name| !name.trim().is_empty())
                            .cloned()
                            .unwrap_or_else(|| format!("Shape {}", index + 1)),
                        deltas: moved?.map(vec3).collect(),
                        weight: shown.get(index).copied().unwrap_or(0.0),
                    })
                })
                .collect();

            let mut out_primitive = Primitive {
                positions,
                normals,
                uvs,
                colors,
                indices,
                material: primitive.material().index(),
                joints,
                weights,
                morphs,
            };
            let count = out_primitive.positions.len() as u32;
            let before = out_primitive.indices.len();
            out_primitive.indices = out_primitive
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|triangle| triangle.iter().all(|index| *index < count))
                .flatten()
                .copied()
                .collect();
            if out_primitive.indices.len() != before {
                scene.warn(format!(
                    "'{name}' names vertices it does not have; those triangles were dropped"
                ));
            }
            if out_primitive.is_drawable() {
                out.primitives.push(out_primitive);
            }
        }
        scene.meshes.push(out);
    }
}

fn expand_strip(indices: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(indices.len().saturating_sub(2) * 3);
    for (offset, window) in indices.windows(3).enumerate() {
        if offset % 2 == 0 {
            out.extend_from_slice(&[window[0], window[1], window[2]]);
        } else {
            out.extend_from_slice(&[window[0], window[2], window[1]]);
        }
    }
    out
}

fn expand_fan(indices: &[u32]) -> Vec<u32> {
    let Some((&hub, rest)) = indices.split_first() else {
        return Vec::new();
    };
    rest.windows(2)
        .flat_map(|pair| [hub, pair[0], pair[1]])
        .collect()
}

fn read_nodes(document: &gltf::Document, scene: &mut ImportedScene) {
    scene.nodes = document
        .nodes()
        .map(|node| ImportedNode {
            name: node.name().unwrap_or("Node").to_owned(),
            transform: Mat4::from_cols_array_2d(&node.transform().matrix()),
            mesh: node.mesh().map(|mesh| mesh.index()),
            skin: node.skin().map(|skin| skin.index()),
            morph_weights: node.weights().unwrap_or_default().to_vec(),
            children: node.children().map(|child| child.index()).collect(),
        })
        .collect();
    scene.roots = document
        .default_scene()
        .or_else(|| document.scenes().next())
        .map(|default| default.nodes().map(|node| node.index()).collect())
        .unwrap_or_default();
    if scene.roots.is_empty() {
        let mut claimed = vec![false; scene.nodes.len()];
        for node in &scene.nodes {
            for child in &node.children {
                if let Some(slot) = claimed.get_mut(*child) {
                    *slot = true;
                }
            }
        }
        scene.roots = claimed
            .iter()
            .enumerate()
            .filter(|(_, claimed)| !**claimed)
            .map(|(index, _)| index)
            .collect();
    }
    for node in document.nodes() {
        let name = node.name().unwrap_or("Node").to_owned();
        if let Some(light) = node.light() {
            use gltf::khr_lights_punctual::Kind;
            let bridge = node
                .extras()
                .as_ref()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw.get()).ok())
                .and_then(|extras| extras.get("_asterune_light").cloned());
            let area = bridge
                .as_ref()
                .and_then(|hints| hints.get("areaSize"))
                .and_then(|size| serde_json::from_value::<[f32; 2]>(size.clone()).ok());
            let colour = Vec3::from_array(light.color()).max(Vec3::ZERO);
            let brightest = colour.max_element().max(1e-6);
            scene.lights.push(ImportedLight {
                name: bridge
                    .as_ref()
                    .and_then(|hints| hints.get("name"))
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| light.name())
                    .unwrap_or(&name)
                    .to_owned(),
                node: node.index(),
                kind: match light.kind() {
                    Kind::Directional => LightKind::Directional,
                    Kind::Point => area.map_or(LightKind::Point, |[width, height]| {
                        LightKind::Area { width, height }
                    }),
                    Kind::Spot {
                        inner_cone_angle,
                        outer_cone_angle,
                    } => LightKind::Spot {
                        inner: (inner_cone_angle * 2.0).to_degrees(),
                        outer: (outer_cone_angle * 2.0).to_degrees(),
                    },
                },
                color: (colour / brightest).to_array(),
                intensity: light.intensity() * brightest,
                range: light.range(),
                shadows: bridge
                    .as_ref()
                    .and_then(|hints| hints.get("shadows"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true),
                direction: Vec3::NEG_Z,
            });
        }
        if let Some(camera) = node.camera()
            && let gltf::camera::Projection::Perspective(perspective) = camera.projection()
        {
            scene.cameras.push(ImportedCamera {
                name: camera.name().map_or_else(|| name.clone(), str::to_owned),
                node: node.index(),
                fov: perspective.yfov().to_degrees().clamp(1.0, 170.0),
                forward: Vec3::NEG_Z,
                up: Vec3::Y,
            });
        }
    }
}

fn keep_heaviest(
    joints: &mut [u16; 4],
    weights: &mut [f32; 4],
    more: [u16; 4],
    pull: [f32; 4],
) -> bool {
    let mut all: Vec<(u16, f32)> = joints
        .iter()
        .copied()
        .zip(weights.iter().copied())
        .chain(more.into_iter().zip(pull))
        .collect();
    all.sort_by(|left, right| right.1.total_cmp(&left.1));
    for (slot, (joint, weight)) in all.iter().take(4).enumerate() {
        joints[slot] = *joint;
        weights[slot] = *weight;
    }
    all[4..].iter().any(|(_, weight)| *weight > 0.0)
}

fn read_skins(
    document: &gltf::Document,
    buffers: &[gltf::buffer::Data],
    scene: &mut ImportedScene,
) {
    let count = scene.nodes.len();
    for skin in document.skins() {
        let joints: Vec<usize> = skin.joints().map(|joint| joint.index()).collect();
        if joints.iter().any(|index| *index >= count) {
            scene.warn("a skeleton in this file names joints that are not in the scene");
            scene.skins.push(ImportedSkin::default());
            continue;
        }
        let reader = skin.reader(|buffer| buffers.get(buffer.index()).map(|data| &data.0[..]));
        let inverse_bind: Vec<Mat4> = reader
            .read_inverse_bind_matrices()
            .map(|matrices| {
                matrices
                    .map(|matrix| Mat4::from_cols_array_2d(&matrix))
                    .collect()
            })
            .unwrap_or_default();
        scene.skins.push(ImportedSkin {
            name: skin.name().unwrap_or("Skeleton").to_owned(),
            joints,
            inverse_bind,
        });
    }
}

fn read_animations(
    document: &gltf::Document,
    buffers: &[gltf::buffer::Data],
    scene: &mut ImportedScene,
) {
    let mut morphs = false;
    for (index, animation) in document.animations().enumerate() {
        let mut channels = Vec::new();
        for channel in animation.channels() {
            let node = channel.target().node().index();
            let reader =
                channel.reader(|buffer| buffers.get(buffer.index()).map(|data| &data.0[..]));
            let Some(times) = reader.read_inputs().map(Iterator::collect::<Vec<f32>>) else {
                continue;
            };
            let (path, values): (ChannelPath, Vec<[f32; 4]>) = match reader.read_outputs() {
                Some(gltf::animation::util::ReadOutputs::Translations(values)) => (
                    ChannelPath::Translation,
                    values.map(|[x, y, z]| [x, y, z, 0.0]).collect(),
                ),
                Some(gltf::animation::util::ReadOutputs::Rotations(values)) => {
                    (ChannelPath::Rotation, values.into_f32().collect())
                }
                Some(gltf::animation::util::ReadOutputs::Scales(values)) => (
                    ChannelPath::Scale,
                    values.map(|[x, y, z]| [x, y, z, 0.0]).collect(),
                ),
                Some(gltf::animation::util::ReadOutputs::MorphTargetWeights(_)) => {
                    morphs = true;
                    continue;
                }
                None => continue,
            };
            let interpolation = match channel.sampler().interpolation() {
                gltf::animation::Interpolation::Step => Interpolation::Step,
                gltf::animation::Interpolation::Linear => Interpolation::Linear,
                gltf::animation::Interpolation::CubicSpline => Interpolation::CubicSpline,
            };
            let expected = if interpolation == Interpolation::CubicSpline {
                times.len() * 3
            } else {
                times.len()
            };
            if times.is_empty() || values.len() < expected {
                scene.warn("an animation channel with too few values was skipped");
                continue;
            }
            channels.push(ImportedChannel {
                node,
                path,
                interpolation,
                times,
                values,
            });
        }
        if channels.is_empty() {
            continue;
        }
        scene.animations.push(ImportedAnimation {
            name: animation
                .name()
                .filter(|name| !name.trim().is_empty())
                .map_or_else(|| format!("Animation{}", index + 1), str::to_owned),
            channels,
        });
    }
    if morphs {
        scene.warn("shape-key (morph target) animation was skipped");
    }
}

fn note_skipped(document: &gltf::Document, scene: &mut ImportedScene) {
    if !scene.is_rigged() && document.animations().next().is_some() {
        let count = document.animations().count();
        scene.warn(format!("skipped {count} animation(s): model has no rig"));
    }
    if document.cameras().any(|camera| {
        matches!(
            camera.projection(),
            gltf::camera::Projection::Orthographic(_)
        )
    }) {
        scene.warn("orthographic cameras were skipped");
    }
    if document
        .extensions_used()
        .any(|name| name.contains("draco"))
    {
        scene.warn(
            "this file uses Draco compression, which this build cannot decompress; re-export \
             with compression off",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blender_area_proxies_restore_rectangles_and_shadow_settings() {
        let document = gltf::Gltf::from_slice(
            br#"{
            "asset":{"version":"2.0"},
            "extensionsUsed":["KHR_lights_punctual"],
            "extensions":{"KHR_lights_punctual":{"lights":[{"type":"point"}]}},
            "nodes":[{"extensions":{"KHR_lights_punctual":{"light":0}},
                "extras":{"_asterune_light":{"areaSize":[2,4],"shadows":false}}}],
            "scenes":[{"nodes":[0]}], "scene":0
        }"#,
        )
        .unwrap()
        .document;
        let mut scene = ImportedScene::new("Area", SourceFormat::Gltf);
        read_nodes(&document, &mut scene);
        assert_eq!(
            scene.lights[0].kind,
            LightKind::Area {
                width: 2.0,
                height: 4.0
            }
        );
        assert!(!scene.lights[0].shadows);
    }

    #[test]
    fn black_emissive_textures_do_not_generate_lamp_lights() {
        let document = gltf::Gltf::from_slice(
            br#"{
            "asset":{"version":"2.0"},
            "images":[{"uri":"black.png"}],
            "textures":[{"source":0}],
            "materials":[{"emissiveFactor":[1,1,1],"emissiveTexture":{"index":0}}]
        }"#,
        )
        .unwrap()
        .document;
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let texture = ImportedTexture::read(bytes.into_inner(), "black.png").unwrap();
        let mut scene = ImportedScene::new("Black", SourceFormat::Gltf);
        read_materials(&document, &[texture], &mut scene);
        assert_eq!(scene.materials[0].emissive_average, Some([0.0; 3]));
    }

    #[test]
    fn strip_alternates_winding() {
        assert_eq!(expand_strip(&[0, 1, 2, 3]), vec![0, 1, 2, 1, 3, 2]);
    }

    #[test]
    fn fan_shares_first_index() {
        assert_eq!(expand_fan(&[0, 1, 2, 3]), vec![0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn empty_fan_yields_no_triangles() {
        assert!(expand_fan(&[]).is_empty());
        assert!(expand_fan(&[7]).is_empty());
    }
}
