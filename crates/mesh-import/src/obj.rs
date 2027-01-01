use std::collections::HashMap;
use std::path::Path;

use anyhow::{Result, bail};
use glam::{Vec2, Vec3};

use crate::dependency::{beside, read as read_dependency};
use crate::scene::{
    ImportedMaterial, ImportedMesh, ImportedNode, ImportedScene, Primitive, SourceFormat, UpAxis,
};
use crate::texture::ImportedTexture;

struct ObjFace {
    corners: Vec<(i64, Option<i64>, Option<i64>)>,
    material: Option<usize>,
    positions: usize,
    uvs: usize,
    normals: usize,
}

type CornerKey = (Option<usize>, usize, Option<usize>, Option<usize>);

#[derive(Default)]
struct ObjObject {
    name: String,
    faces: Vec<ObjFace>,
}

pub fn read(text: &str, base: Option<&Path>, name: &str) -> Result<ImportedScene> {
    let mut scene = ImportedScene::new(name, SourceFormat::Obj);
    scene.up = UpAxis::Z;

    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<Vec2> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut objects: Vec<ObjObject> = Vec::new();
    let mut material_names: Vec<String> = Vec::new();
    let mut current_material: Option<usize> = None;
    let mut libraries: Vec<String> = Vec::new();
    let mut saw_object = false;

    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(keyword) = words.next() else {
            continue;
        };
        match keyword {
            "v" => positions.push(read_vec3(&mut words)),
            "vt" => {
                let uv = read_vec2(&mut words);
                uvs.push(Vec2::new(uv.x, 1.0 - uv.y));
            }
            "vn" => normals.push(read_vec3(&mut words)),
            "f" => {
                let corners: Vec<(i64, Option<i64>, Option<i64>)> =
                    words.filter_map(read_corner).collect();
                if corners.len() < 3 {
                    continue;
                }
                let object = ensure_object(&mut objects, name);
                object.faces.push(ObjFace {
                    corners,
                    material: current_material,
                    positions: positions.len(),
                    uvs: uvs.len(),
                    normals: normals.len(),
                });
            }
            "o" => {
                saw_object = true;
                objects.push(ObjObject {
                    name: rest(line).unwrap_or_else(|| name.to_owned()),
                    faces: Vec::new(),
                });
            }
            "g" => {
                if !saw_object {
                    objects.push(ObjObject {
                        name: rest(line).unwrap_or_else(|| name.to_owned()),
                        faces: Vec::new(),
                    });
                }
            }
            "usemtl" => {
                let wanted = rest(line).unwrap_or_default();
                current_material = Some(index_of(&mut material_names, &wanted));
            }
            "mtllib" => {
                if let Some(names) = rest(line) {
                    libraries.extend(names.split_whitespace().map(str::to_owned));
                }
            }
            "l" => scene.warn("skipped line elements (only surfaces are imported)"),
            "s" => {}
            "curv" | "curv2" | "surf" | "cstype" | "deg" | "bmat" | "step" | "parm" | "trim"
            | "hole" | "scrv" | "sp" | "end" => scene.warn(
                "free-form curves and surfaces were skipped; export the model as polygons to \
                 bring them in",
            ),
            _ => {}
        }
    }

    if positions.is_empty() {
        bail!("this OBJ declares no vertices");
    }

    scene.materials = read_material_library(&material_names, &libraries, base, &mut scene.warnings);
    crate::texture::resolve_emissive_averages(&mut scene.materials);
    build(&mut scene, &positions, &uvs, &normals, objects, name);

    if scene.is_empty() {
        bail!("this OBJ declares vertices but no faces, so there is no surface to import");
    }
    Ok(scene)
}

fn ensure_object<'a>(objects: &'a mut Vec<ObjObject>, fallback: &str) -> &'a mut ObjObject {
    if objects.is_empty() {
        objects.push(ObjObject {
            name: fallback.to_owned(),
            faces: Vec::new(),
        });
    }
    objects.last_mut().expect("just ensured non-empty")
}

fn rest(line: &str) -> Option<String> {
    let value = line.split_once(char::is_whitespace)?.1.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn index_of(names: &mut Vec<String>, wanted: &str) -> usize {
    if let Some(index) = names.iter().position(|name| name == wanted) {
        return index;
    }
    names.push(wanted.to_owned());
    names.len() - 1
}

fn read_vec3<'a>(words: &mut impl Iterator<Item = &'a str>) -> Vec3 {
    let mut next = || {
        words
            .next()
            .and_then(|w| w.parse::<f32>().ok())
            .unwrap_or(0.0)
    };
    Vec3::new(next(), next(), next())
}

fn read_vec2<'a>(words: &mut impl Iterator<Item = &'a str>) -> Vec2 {
    let mut next = || {
        words
            .next()
            .and_then(|w| w.parse::<f32>().ok())
            .unwrap_or(0.0)
    };
    Vec2::new(next(), next())
}

fn read_corner(word: &str) -> Option<(i64, Option<i64>, Option<i64>)> {
    let mut parts = word.split('/');
    let position = parts.next()?.parse::<i64>().ok()?;
    let uv = parts.next().and_then(|value| value.parse::<i64>().ok());
    let normal = parts.next().and_then(|value| value.parse::<i64>().ok());
    Some((position, uv, normal))
}

fn resolve(index: i64, len: usize) -> Option<usize> {
    let resolved = if index > 0 {
        (index - 1) as usize
    } else if index < 0 {
        len.checked_sub((-index) as usize)?
    } else {
        return None;
    };
    (resolved < len).then_some(resolved)
}

fn build(
    scene: &mut ImportedScene,
    positions: &[Vec3],
    uvs: &[Vec2],
    normals: &[Vec3],
    objects: Vec<ObjObject>,
    fallback: &str,
) {
    for object in objects {
        if object.faces.is_empty() {
            continue;
        }
        let mut order: Vec<Option<usize>> = Vec::new();
        let mut buckets: HashMap<Option<usize>, Primitive> = HashMap::new();
        let mut seen: HashMap<CornerKey, u32> = HashMap::new();
        let mut dropped = false;

        for face in &object.faces {
            let material = face.material;
            let primitive = buckets.entry(material).or_insert_with(|| {
                order.push(material);
                Primitive {
                    material,
                    ..Default::default()
                }
            });

            let mut corners: Vec<u32> = Vec::with_capacity(face.corners.len());
            for (position, uv, normal) in &face.corners {
                let Some(position) = resolve(*position, face.positions) else {
                    dropped = true;
                    continue;
                };
                let uv = uv.and_then(|index| resolve(index, face.uvs));
                let normal = normal.and_then(|index| resolve(index, face.normals));
                let key = (material, position, uv, normal);
                let vertex = *seen.entry(key).or_insert_with(|| {
                    primitive.positions.push(positions[position]);
                    primitive
                        .uvs
                        .push(uv.map(|index| uvs[index]).unwrap_or(Vec2::ZERO));
                    primitive
                        .normals
                        .push(normal.map(|index| normals[index]).unwrap_or(Vec3::ZERO));
                    (primitive.positions.len() - 1) as u32
                });
                corners.push(vertex);
            }
            if corners.len() < 3 {
                dropped = true;
                continue;
            }
            for pair in corners[1..].windows(2) {
                primitive
                    .indices
                    .extend_from_slice(&[corners[0], pair[0], pair[1]]);
            }
        }

        if dropped {
            scene.warn(
                "some faces named vertices this file does not declare; those faces were dropped",
            );
        }
        let primitives: Vec<Primitive> = order
            .into_iter()
            .filter_map(|material| buckets.remove(&material))
            .filter(Primitive::is_drawable)
            .map(|mut primitive| {
                if primitive.normals.contains(&Vec3::ZERO) {
                    primitive.normals.clear();
                }
                if primitive.uvs.iter().all(|uv| *uv == Vec2::ZERO) {
                    primitive.uvs.clear();
                }
                primitive
            })
            .collect();
        if primitives.is_empty() {
            continue;
        }

        let name = if object.name.is_empty() {
            fallback.to_owned()
        } else {
            object.name.clone()
        };
        scene.meshes.push(ImportedMesh {
            name: name.clone(),
            primitives,
        });
        scene.nodes.push(ImportedNode {
            name,
            transform: glam::Mat4::IDENTITY,
            mesh: Some(scene.meshes.len() - 1),
            skin: None,
            morph_weights: Vec::new(),
            children: Vec::new(),
        });
        scene.roots.push(scene.nodes.len() - 1);
    }
}

fn read_material_library(
    names: &[String],
    libraries: &[String],
    base: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Vec<ImportedMaterial> {
    let mut materials: Vec<ImportedMaterial> = names
        .iter()
        .map(|name| ImportedMaterial {
            name: name.clone(),
            ..Default::default()
        })
        .collect();
    if libraries.is_empty() || materials.is_empty() {
        return materials;
    }
    let Some(base) = base else {
        warnings.push(
            "this OBJ names a material library, but the file was read without a directory to \
             find it in; every surface came in white"
                .to_owned(),
        );
        return materials;
    };

    for library in libraries {
        let Some(path) = beside(base, library) else {
            warnings.push(format!(
                "'{library}' is not a path beside the model, so it was not read; the materials \
                 it holds came in white"
            ));
            continue;
        };
        let Ok(text) = read_dependency(&path)
            .and_then(|bytes| String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("not text")))
        else {
            warnings.push(format!(
                "'{library}' could not be read beside the model; the materials it holds came in \
                 white"
            ));
            continue;
        };
        apply_mtl(
            &text,
            path.parent().unwrap_or(base),
            &mut materials,
            warnings,
        );
    }
    materials
}

fn apply_mtl(
    text: &str,
    base: &Path,
    materials: &mut [ImportedMaterial],
    warnings: &mut Vec<String>,
) {
    let mut current: Option<usize> = None;
    let mut textures: HashMap<String, Option<ImportedTexture>> = HashMap::new();

    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let keyword = line.split_whitespace().next().unwrap_or("");
        match keyword {
            "newmtl" => {
                let name = rest(line).unwrap_or_default();
                current = materials.iter().position(|material| material.name == name);
            }
            "Kd" | "d" | "Tr" | "Ns" | "Ke" | "Pm" | "Pr" | "map_Kd" | "map_Ke" | "map_Pr"
            | "map_Pm" | "norm" => {
                let Some(index) = current else { continue };
                let material = &mut materials[index];
                let mut words = line.split_whitespace().skip(1);
                let mut number = || words.next().and_then(|w| w.parse::<f32>().ok());
                match keyword {
                    "Kd" => {
                        let (r, g, b) = (number(), number(), number());
                        if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                            material.base_color = [r, g, b, material.base_color[3]];
                        }
                    }
                    "d" => {
                        if let Some(value) = number() {
                            material.base_color[3] = value.clamp(0.0, 1.0);
                        }
                    }
                    "Tr" => {
                        if let Some(value) = number() {
                            material.base_color[3] = (1.0 - value).clamp(0.0, 1.0);
                        }
                    }
                    "Ns" => {
                        if let Some(value) = number() {
                            material.roughness = (1.0 - (value / 1000.0).clamp(0.0, 1.0)).sqrt();
                        }
                    }
                    "Ke" => {
                        let (r, g, b) = (number(), number(), number());
                        if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                            material.emissive = [r, g, b];
                        }
                    }
                    "Pm" => material.metallic = number().unwrap_or(material.metallic),
                    "Pr" => material.roughness = number().unwrap_or(material.roughness),
                    "map_Kd" | "map_Ke" | "map_Pr" | "map_Pm" | "norm" => {
                        let Some(file) = map_filename(line) else {
                            continue;
                        };
                        let texture = textures
                            .entry(file.clone())
                            .or_insert_with(|| {
                                let path = beside(base, &file)?;
                                ImportedTexture::read(read_dependency(&path).ok()?, file.clone())
                                    .ok()
                            })
                            .clone();
                        if texture.is_none() {
                            warnings.push(format!(
                                "texture '{file}' could not be read beside its material library"
                            ));
                        }
                        match keyword {
                            "map_Kd" => {
                                material.texture_name = Some(file);
                                material.color_texture = texture;
                            }
                            "map_Ke" => material.emissive_texture = texture,
                            "map_Pr" => material.roughness_texture = texture,
                            "map_Pm" => material.metalness_texture = texture,
                            "norm" => material.normal_texture = texture,
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn map_filename(line: &str) -> Option<String> {
    let words: Vec<&str> = line.split_whitespace().skip(1).collect();
    let mut at = 0usize;
    while at < words.len() && words[at].starts_with('-') {
        let option = words[at];
        at += 1;
        match option {
            "-o" | "-s" | "-t" => {
                for _ in 0..3 {
                    if at < words.len() && words[at].parse::<f32>().is_ok() {
                        at += 1;
                    } else {
                        break;
                    }
                }
            }
            "-mm" => at = (at + 2).min(words.len()),
            "-blendu" | "-blendv" | "-boost" | "-texres" | "-clamp" | "-bm" | "-imfchan"
            | "-type" | "-cc" => at = (at + 1).min(words.len()),
            _ => at = (at + 1).min(words.len()),
        }
    }
    (at < words.len()).then(|| words[at..].join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obj_lamp_lights_follow_emission_texture() {
        let directory = asterune_testkit::scratch("obj-emission");
        asterune_platform::fs::write(
            directory.join("lamp.mtl"),
            "newmtl Lamp\nKe 1 1 1\nmap_Ke lamp.png\n",
        )
        .unwrap();
        let source = "mtllib lamp.mtl\nusemtl Lamp\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        for (value, emits) in [(0, false), (255, true)] {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([value, value, value, 255]))
                .save(directory.join("lamp.png"))
                .unwrap();
            let scene = read(source, Some(&directory), "Lamp").unwrap();
            let plan = crate::plan::plan(&scene, &Default::default()).unwrap();
            assert_eq!(plan.report.surface_lights > 0, emits);
        }
    }

    #[test]
    fn negative_index_resolves_relative() {
        assert_eq!(resolve(-1, 3), Some(2));
        assert_eq!(resolve(1, 3), Some(0));
        assert_eq!(resolve(0, 3), None);
        assert_eq!(resolve(-4, 3), None);
        assert_eq!(resolve(4, 3), None);
    }

    #[test]
    fn negative_face_index_ignores_later_vertices() {
        let text = "\
v 0 0 0
v 1 0 0
v 0 1 0
f -3 -2 -1
v 100 100 100
";
        let scene = read(text, None, "early").expect("reads");
        let primitive = &scene.meshes[0].primitives[0];
        assert_eq!(primitive.positions.len(), 3);
        assert!(
            primitive
                .positions
                .iter()
                .all(|point| point.max_element() <= 1.0),
            "negative indices are relative to the declarations at the face, not EOF: {:?}",
            primitive.positions
        );
    }

    #[test]
    fn quad_has_two_triangles_four_vertices() {
        let text = "\
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
f 1 2 3 4
";
        let scene = read(text, None, "quad").expect("reads");
        let primitive = &scene.meshes[0].primitives[0];
        assert_eq!(primitive.positions.len(), 4);
        assert_eq!(primitive.indices.len(), 6, "a quad is two triangles");
    }

    #[test]
    fn materials_become_primitives_in_order() {
        let text = "\
v 0 0 0
v 1 0 0
v 1 1 0
usemtl wall
f 1 2 3
usemtl glass
f 3 2 1
";
        let scene = read(text, None, "two").expect("reads");
        let primitives = &scene.meshes[0].primitives;
        assert_eq!(primitives.len(), 2);
        assert_eq!(scene.materials[0].name, "wall");
        assert_eq!(scene.materials[1].name, "glass");
        assert_eq!(primitives[0].material, Some(0));
        assert_eq!(primitives[1].material, Some(1));
    }

    #[test]
    fn uv_seam_splits_vertex() {
        let text = "\
v 0 0 0
v 1 0 0
v 1 1 0
vt 0 0
vt 1 0
vt 1 1
vt 0 1
f 1/1 2/2 3/3
f 1/4 3/3 2/2
";
        let scene = read(text, None, "seam").expect("reads");
        let primitive = &scene.meshes[0].primitives[0];
        assert_eq!(
            primitive.positions.len(),
            4,
            "vertex 1 appears at two texture coordinates, so it is two vertices"
        );
    }

    #[test]
    fn object_statement_creates_nodes() {
        let text = "\
v 0 0 0
v 1 0 0
v 1 1 0
o left
f 1 2 3
o right
f 3 2 1
";
        let scene = read(text, None, "two").expect("reads");
        assert_eq!(scene.nodes.len(), 2);
        assert_eq!(scene.nodes[0].name, "left");
        assert_eq!(scene.nodes[1].name, "right");
    }

    #[test]
    fn map_filename_skips_options() {
        assert_eq!(
            map_filename("map_Kd -s 1 1 1 -o 0 0 0 brick.png").as_deref(),
            Some("brick.png")
        );
        assert_eq!(map_filename("map_Kd wall.png").as_deref(), Some("wall.png"));
        assert_eq!(
            map_filename("map_Kd -clamp on -type sphere brick.png").as_deref(),
            Some("brick.png")
        );
    }

    #[test]
    fn obj_without_faces_rejected() {
        let error = read("v 0 0 0\n", None, "empty").expect_err("no faces");
        assert!(error.to_string().contains("no faces"), "{error}");
    }
}
