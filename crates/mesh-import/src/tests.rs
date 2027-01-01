use std::path::Path;

use glam::Vec3;

use crate::plan::{Grouping, ImportOptions};

const WORLD_UNITS_PER_METRE: f32 = 1.0;
use crate::scene::SourceFormat;
use crate::{capabilities, detect, plan, read_bytes, read_path, read_unknown, sniff};

const CUBE_OBJ: &str = "\
mtllib cube.mtl
o Cube
v -0.5 -0.5 -0.5
v 0.5 -0.5 -0.5
v 0.5 0.5 -0.5
v -0.5 0.5 -0.5
v -0.5 -0.5 0.5
v 0.5 -0.5 0.5
v 0.5 0.5 0.5
v -0.5 0.5 0.5
usemtl Body
f 1 4 3 2
f 5 6 7 8
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4 1 5 8
";

fn cube_stl() -> String {
    let corners = [
        [-0.5f32, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let quads = [
        [0usize, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut out = String::from("solid cube\n");
    for quad in quads {
        for triangle in [[quad[0], quad[1], quad[2]], [quad[0], quad[2], quad[3]]] {
            out.push_str(" facet normal 0 0 0\n  outer loop\n");
            for corner in triangle {
                let [x, y, z] = corners[corner];
                out.push_str(&format!("   vertex {x} {y} {z}\n"));
            }
            out.push_str("  endloop\n endfacet\n");
        }
    }
    out.push_str("endsolid cube\n");
    out
}

fn cube_ply() -> String {
    let corners = [
        [-0.5f32, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let quads = [
        [0usize, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut out = String::from(
        "ply\nformat ascii 1.0\nelement vertex 8\nproperty float x\nproperty float y\nproperty \
         float z\nelement face 6\nproperty list uchar int vertex_indices\nend_header\n",
    );
    for [x, y, z] in corners {
        out.push_str(&format!("{x} {y} {z}\n"));
    }
    for quad in quads {
        out.push_str(&format!(
            "4 {} {} {} {}\n",
            quad[0], quad[1], quad[2], quad[3]
        ));
    }
    out
}

fn import(bytes: &[u8], format: SourceFormat) -> crate::ImportPlan {
    let scene = read_bytes(bytes, format, None, "Cube").expect("reads");
    plan::plan(&scene, &ImportOptions::default()).expect("plans")
}

#[test]
fn cube_imports_identically_across_formats() {
    let obj = import(CUBE_OBJ.as_bytes(), SourceFormat::Obj);
    let stl = import(cube_stl().as_bytes(), SourceFormat::Stl);
    let ply = import(cube_ply().as_bytes(), SourceFormat::Ply);

    for (label, plan) in [("obj", &obj), ("stl", &stl), ("ply", &ply)] {
        let [only] = &plan.root.children[..] else {
            panic!(
                "{label} should import as one part, got {} ",
                plan.report.parts
            )
        };
        let part = only.part.as_ref().expect("a part");
        assert_eq!(part.mesh.face_count(), 6, "{label}: a cube is six faces");
        assert_eq!(part.mesh.vertex_count(), 8, "{label}: and eight corners");
        assert_eq!(
            part.mesh.triangle_count(),
            12,
            "{label}: and twelve triangles"
        );
        for axis in part.size.to_array() {
            assert!(
                (axis - WORLD_UNITS_PER_METRE).abs() < 1e-2,
                "{label}: a one-metre cube is a metre, got {axis}"
            );
        }
    }
    assert_eq!(stl.report.rebuilt, (12, 6));
}

#[test]
fn formats_sniffed_from_bytes() {
    assert_eq!(sniff(CUBE_OBJ.as_bytes()), Some(SourceFormat::Obj));
    assert_eq!(sniff(cube_stl().as_bytes()), Some(SourceFormat::Stl));
    assert_eq!(sniff(cube_ply().as_bytes()), Some(SourceFormat::Ply));
    assert_eq!(sniff(b"glTF\x02\x00\x00\x00"), Some(SourceFormat::Glb));
    assert_eq!(sniff(b"hello there"), None);
}

#[test]
fn extension_detection_is_case_insensitive() {
    assert_eq!(detect(Path::new("/x/y.GLB")), Some(SourceFormat::Glb));
    assert_eq!(detect(Path::new("/x/y.obj")), Some(SourceFormat::Obj));
    assert_eq!(detect(Path::new("/x/y.Blend")), Some(SourceFormat::Blend));
    assert_eq!(detect(Path::new("/x/y.txt")), None);
}

#[test]
fn read_unknown_matches_named_read() {
    let scene = read_unknown(CUBE_OBJ.as_bytes(), None, "Cube").expect("reads");
    assert_eq!(scene.format, SourceFormat::Obj);
    assert_eq!(scene.triangle_count(), 12);
}

#[test]
fn non_model_error_lists_formats() {
    let error = crate::read_path(Path::new("/tmp/nothing.txt")).expect_err("refused");
    let message = error.to_string();
    assert!(message.contains(".glb"), "{message}");
    assert!(message.contains(".obj"), "{message}");
}

#[test]
fn bridged_formats_require_blender() {
    assert!(SourceFormat::Blend.needs_blender());
    assert!(!SourceFormat::Fbx.needs_blender());
    assert!(!SourceFormat::Glb.needs_blender());
    let error = read_bytes(b"nonsense", SourceFormat::Collada, None, "x").expect_err("refused");
    assert!(error.to_string().contains("Blender"), "{error}");
    let error = read_bytes(b"nonsense", SourceFormat::Fbx, None, "x").expect_err("refused");
    assert!(error.to_string().contains("not an FBX"), "{error}");
}

#[test]
fn capabilities_include_native_formats() {
    let capabilities = crate::capabilities();
    assert_eq!(
        capabilities.native.len(),
        6,
        "glb, gltf, fbx, obj, stl, ply"
    );
    assert!(capabilities.accepts(Path::new("thing.fbx")));
    assert!(capabilities.extensions().contains(&"glb"));
    assert!(capabilities.accepts(Path::new("thing.obj")));
    assert_eq!(
        capabilities.accepts(Path::new("thing.blend")),
        capabilities.blender.is_some()
    );
}

#[test]
fn report_includes_reader_warnings() {
    let scene = read_bytes(cube_stl().as_bytes(), SourceFormat::Stl, None, "Cube").expect("reads");
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    assert!(
        plan.report
            .warnings
            .iter()
            .any(|warning| warning.contains("no materials")),
        "{:?}",
        plan.report.warnings
    );
}

#[test]
fn single_object_uses_group_file_origin() {
    let moved = CUBE_OBJ
        .replace("v -0.5", "v 1.5")
        .replace("v 0.5", "v 2.5");
    for grouping in [Grouping::Faithful, Grouping::ByMaterial, Grouping::Single] {
        let scene = read_bytes(moved.as_bytes(), SourceFormat::Obj, None, "Cube").expect("reads");
        let options = ImportOptions {
            grouping,
            ..Default::default()
        };
        let plan = plan::plan(&scene, &options).expect("plans");
        assert_eq!(plan.root.name, "Cube");
        assert_eq!(plan.root.position, Vec3::ZERO, "{grouping:?}");
        assert!(plan.root.part.is_none());
        let [only] = &plan.root.children[..] else {
            panic!("{grouping:?}: one part, straight under the group");
        };
        assert!(only.children.is_empty());
        let part = only.part.as_ref().expect("a part");
        assert!(part.position.abs_diff_eq(Vec3::X * 2.0, 1e-4));
        assert_eq!(plan.report.parts, 1);
    }
}

const WAVER: &[u8] = include_bytes!("../fixtures/waver.glb");

#[test]
fn blender_rig_imports_animation() {
    let scene = read_bytes(WAVER, SourceFormat::Glb, None, "waver").expect("reads");
    assert!(scene.is_rigged());
    assert_eq!(scene.animations.len(), 1);
    assert_eq!(scene.animations[0].name, "Wave");
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    let skeleton = plan.skeleton.as_ref().expect("the skeleton");
    assert_eq!(skeleton.bones.len(), 3);
    assert_eq!(plan.report.animations, 1);
    let clip = &plan.clips[0];
    assert!(clip.length > 1.0 && clip.length < 1.5, "{}", clip.length);
    let moved: Vec<&str> = clip
        .tracks
        .iter()
        .map(|track| skeleton.bones[track.bone].name.as_str())
        .collect();
    for bone in ["Hips", "Spine", "RightArm"] {
        assert!(moved.contains(&bone), "{bone} is animated: {moved:?}");
    }
    let arm = clip
        .tracks
        .iter()
        .find(|track| skeleton.bones[track.bone].name == "RightArm")
        .unwrap();
    let peak = arm
        .keys
        .iter()
        .map(|(_, rotation)| rotation.angle_between(glam::Quat::IDENTITY))
        .fold(0.0f32, f32::max);
    let highest = 0.8 * 60f32.to_radians().sin();
    assert!(
        (peak - highest).abs() < 0.03,
        "the arm swings {highest} rad at most: {peak}"
    );
}

#[test]
#[ignore = "needs Blender"]
fn blender_shape_keys_pass_through_modifiers() {
    let blender = capabilities().blender.expect("Blender is installed");
    let dir = asterune_testkit::scratch("blender-shapes");
    let file = dir.join("shapes.blend");
    let made = std::process::Command::new(&blender.program)
        .args(&blender.leading)
        .args(["--background", "--factory-startup", "--python"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shapes.py"))
        .arg("--")
        .arg(&file)
        .output()
        .unwrap();
    assert!(file.is_file(), "{}", String::from_utf8_lossy(&made.stderr));
    let scene = read_path(&file).expect("reads");
    let cube = &scene.meshes[0].primitives[0];
    let [tall] = &cube.morphs[..] else {
        panic!("one shape key: {}", cube.morphs.len());
    };
    assert_eq!((tall.name.as_str(), tall.weight), ("Tall", 0.5));
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for (at, delta) in cube.positions.iter().zip(&tall.deltas) {
        (low, high) = (low.min(at.x), high.max(at.x));
        let wanted = if at.y > 0.0 { Vec3::Y } else { Vec3::ZERO };
        assert!(delta.abs_diff_eq(wanted, 1e-5), "{at}: {delta}");
    }
    assert!((high - low - 4.0).abs() < 1e-5, "both cubes: {low}..{high}");
    std::fs::remove_dir_all(dir).unwrap();
}
