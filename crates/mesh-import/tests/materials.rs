use std::io::Cursor;

use asterune_mesh_import::{ImportOptions, PlanNode, PlanPart, SourceFormat, plan, read_bytes};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

fn parts(node: &PlanNode) -> Vec<&PlanPart> {
    node.part
        .iter()
        .chain(node.children.iter().flat_map(parts))
        .collect()
}

fn fixture() -> (serde_json::Value, Vec<u8>, Vec<u8>) {
    let values: [f32; 24] = [
        0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1., 0., 0., 1., 0., 0.,
        1.,
    ];
    let bin = values
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect::<Vec<_>>();
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([64, 128, 192, 96]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let doc = json!({
        "asset":{"version":"2.0"}, "scene":0, "scenes":[{"nodes":[0,1]}],
        "nodes":[{"mesh":0}, {"mesh":0, "translation":[2,0,0],"scale":[-1,1,1]}],
        "buffers":[{"byteLength":bin.len(),"uri":format!("data:application/octet-stream;base64,{}", STANDARD.encode(&bin))}],
        "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},
                       {"buffer":0,"byteOffset":36,"byteLength":36},
                       {"buffer":0,"byteOffset":72,"byteLength":24}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
                     {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"},
                     {"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"material":0}]}],
        "images":[{"uri":format!("data:image/png;base64,{}",STANDARD.encode(&png))}],
        "textures":[{"source":0}],
        "materials":[{"name":"Paint", "doubleSided":true,"alphaMode":"MASK","alphaCutoff":0.35,
            "pbrMetallicRoughness":{"baseColorFactor":[0.8,0.6,0.4,0.5],"metallicFactor":0.6,"roughnessFactor":0.7,
                "baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":0}},
            "normalTexture":{"index":0,"scale":0.3},"occlusionTexture":{"index":0,"strength":0.4},
            "emissiveTexture":{"index":0},"emissiveFactor":[0.2,0.4,0.6]}]
    });
    (doc, bin, png)
}

#[test]
fn shared_pbr_images_preserve_factors_uvs_and_normals() {
    let (doc, _, png) = fixture();
    let scene = read_bytes(
        &serde_json::to_vec(&doc).unwrap(),
        SourceFormat::Gltf,
        None,
        "Paint",
    )
    .unwrap();
    let material = &scene.materials[0];
    assert_eq!(&*material.color_texture.as_ref().unwrap().bytes, png);
    assert!(std::sync::Arc::ptr_eq(
        &material.color_texture.as_ref().unwrap().bytes,
        &material.normal_texture.as_ref().unwrap().bytes
    ));
    assert_eq!(material.part_color(), [0.8, 0.6, 0.4, 0.5]);
    assert_eq!(material.alpha_mode, 2);
    assert_eq!(material.alpha_cutoff, 0.35);
    assert_eq!(material.normal_scale, 0.3);
    assert_eq!(material.occlusion_strength, 0.4);
    assert!(material.double_sided);
    let plan = plan::plan(&scene, &ImportOptions::default()).unwrap();
    assert_eq!(plan.report.textures, 1);
    assert_eq!(plan.report.parts, 2);
    assert!(plan.report.warnings.is_empty());
    for part in parts(&plan.root) {
        assert_eq!(
            part.transparency, 0.0,
            "mask coverage is not part transparency"
        );
        let world_normal =
            part.rotation * glam::Vec3::from_array(part.mesh.bake().vertices[0].normal);
        assert!((world_normal - glam::Vec3::Z).length() < 1e-5);
        assert!(
            (part.rotation * part.mesh.face_normal(0)).z > 0.99,
            "mirrored triangles keep their facing"
        );
        assert_eq!(part.surface.as_ref().unwrap().roughness, 0.7);
    }
    let disabled = plan::plan(
        &scene,
        &ImportOptions {
            materials: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(disabled.textures.is_empty());
    assert!(
        parts(&disabled.root)
            .iter()
            .all(|part| part.surface.is_none())
    );
}

#[test]
fn gltf_vertex_colors_reach_mesh() {
    let (mut doc, mut bin, _) = fixture();
    let given: [[u8; 4]; 3] = [[255, 0, 0, 51], [0, 102, 0, 255], [0, 0, 255, 255]];
    let plan_of = |doc: &serde_json::Value| {
        let bytes = serde_json::to_vec(doc).unwrap();
        let scene = read_bytes(&bytes, SourceFormat::Gltf, None, "Paint").unwrap();
        plan::plan(&scene, &ImportOptions::default()).unwrap()
    };
    let painted = |doc: &serde_json::Value| -> Vec<Vec<([f32; 2], [f32; 4])>> {
        let plan = plan_of(doc);
        assert!(plan.report.warnings.is_empty(), "{:?}", plan.report);
        parts(&plan.root)
            .iter()
            .map(|part| {
                let vertices = part.mesh.bake().vertices;
                let hundredths = |c: f32| (c * 100.0).round() / 100.0;
                let mut found: Vec<_> = vertices
                    .iter()
                    .map(|v| (v.uv, v.color.map(hundredths)))
                    .collect();
                found.sort_by(|a, b| a.partial_cmp(b).unwrap());
                found
            })
            .collect()
    };

    bin.extend(given.iter().flatten());
    doc["buffers"][0] = json!({
        "byteLength": bin.len(),
        "uri": format!("data:application/octet-stream;base64,{}", STANDARD.encode(&bin)),
    });
    for (list, added) in [
        (
            "bufferViews",
            json!({"buffer":0,"byteOffset":96,"byteLength":12}),
        ),
        (
            "accessors",
            json!({"bufferView":3,"componentType":5121,"normalized":true,"count":3,"type":"VEC4"}),
        ),
    ] {
        doc[list].as_array_mut().unwrap().push(added);
    }
    doc["meshes"][0]["primitives"][0]["attributes"]["COLOR_0"] = json!(3);
    let corners = |first_alpha: f32| {
        vec![
            ([0.0, 0.0], [1.0, 0.0, 0.0, first_alpha]),
            ([0.0, 1.0], [0.0, 0.0, 1.0, 1.0]),
            ([1.0, 0.0], [0.0, 0.4, 0.0, 1.0]),
        ]
    };
    assert_eq!(painted(&doc), vec![corners(0.2); 2]);
    doc["materials"][0]["alphaMode"] = json!("OPAQUE");
    assert_eq!(painted(&doc), vec![corners(1.0); 2], "opaque has no alpha");
}

#[test]
fn glb_buffer_view_images_match_external_percent_encoded_images() {
    let (mut doc, mut bin, png) = fixture();
    let dir = asterune_testkit::scratch_path("textures");
    std::fs::create_dir_all(dir.join("textures")).unwrap();
    std::fs::write(dir.join("textures/color map.png"), &png).unwrap();
    doc["images"][0]["uri"] = json!("textures/color%20map.png");
    let external = read_bytes(
        &serde_json::to_vec(&doc).unwrap(),
        SourceFormat::Gltf,
        Some(&dir),
        "Paint",
    )
    .unwrap();
    let view = doc["bufferViews"].as_array_mut().unwrap();
    view.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":png.len()}));
    doc["images"][0] = json!({"bufferView":3,"mimeType":"image/png"});
    bin.extend_from_slice(&png);
    doc["buffers"][0] = json!({"byteLength":bin.len()});
    let mut json = serde_json::to_vec(&doc).unwrap();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let mut glb = b"glTF".to_vec();
    for value in [
        2,
        (28 + json.len() + bin.len()) as u32,
        json.len() as u32,
        0x4e4f534a,
    ] {
        glb.extend_from_slice(&value.to_le_bytes());
    }
    glb.extend(json);
    for value in [bin.len() as u32, 0x004e4942] {
        glb.extend_from_slice(&value.to_le_bytes());
    }
    glb.extend(bin);
    let embedded = read_bytes(&glb, SourceFormat::Glb, None, "Paint").unwrap();
    assert_eq!(
        external.materials[0]
            .color_texture
            .as_ref()
            .unwrap()
            .content_id,
        embedded.materials[0]
            .color_texture
            .as_ref()
            .unwrap()
            .content_id
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_texture_names_dependency() {
    let (mut doc, _, _) = fixture();
    doc["images"][0]["uri"] = json!("missing-texture.png");
    let error = read_bytes(
        &serde_json::to_vec(&doc).unwrap(),
        SourceFormat::Gltf,
        Some(std::path::Path::new("/tmp")),
        "Paint",
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("missing-texture.png"));
}

#[test]
fn export_uses_single_format_and_separate_collision() {
    let (doc, _, _) = fixture();
    let dir = asterune_testkit::scratch_path("export-folder");
    std::fs::create_dir_all(&dir).unwrap();
    let json = serde_json::to_vec(&doc).unwrap();
    std::fs::write(dir.join("Town.gltf"), &json).unwrap();
    std::fs::write(dir.join("Town_Collision.gltf"), &json).unwrap();
    std::fs::write(
        dir.join("Town.glb"),
        b"alternative format should not be read",
    )
    .unwrap();
    std::fs::write(
        dir.join("Town.fbx"),
        b"alternative format should not be read",
    )
    .unwrap();
    let plan = asterune_mesh_import::import_path(
        &dir,
        &ImportOptions {
            fit: Some(20.0),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(plan.report.parts, 4);
    assert_eq!(plan.report.textures, 1);
    let (collision, visuals) = plan.root.children.split_last().unwrap();
    assert_eq!(collision.name, "Collision");
    let visuals: Vec<_> = visuals.iter().flat_map(parts).collect();
    assert_eq!(visuals.len(), 2);
    assert!(visuals.iter().all(|p| !p.can_collide && !p.collision_only));
    let collisions = parts(collision);
    assert_eq!(collisions.len(), visuals.len());
    for (visual, collider) in visuals.iter().zip(collisions) {
        assert!(collider.collision_only && collider.can_collide && collider.anchored);
        assert_eq!(collider.transparency, 1.0);
        assert!((collider.position - visual.position).length() < 1e-5);
        assert!((collider.size - visual.size).length() < 1e-5);
    }
    std::fs::write(dir.join("Other.gltf"), &json).unwrap();
    assert!(
        asterune_mesh_import::resolve_source(&dir).is_err(),
        "ambiguous folders require a file choice"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn external_buffer_rejects_truncated_data() {
    let (mut doc, bin, _) = fixture();
    doc["buffers"][0] = json!({"byteLength":bin.len(),"uri":"mesh%20data.bin"});
    let model = serde_json::to_vec(&doc).unwrap();
    let folder = asterune_testkit::scratch("gltf-buffer");
    let read = || read_bytes(&model, SourceFormat::Gltf, Some(&folder), "Paint");

    std::fs::write(folder.join("mesh data.bin"), &bin).unwrap();
    let corner = read().unwrap().meshes[0].primitives[0].positions[1];
    assert_eq!(corner.to_array(), [1.0, 0.0, 0.0]);

    std::fs::write(folder.join("mesh data.bin"), &bin[..48]).unwrap();
    assert!(read().is_err());
}
