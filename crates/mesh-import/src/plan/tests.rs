use super::*;
use crate::scene::{
    ImportedMaterial, ImportedMesh, ImportedMorph, ImportedNode, ImportedSkin, Primitive,
};

const WORLD_UNITS_PER_METRE: f32 = 1.0;

fn cube_primitive(material: Option<usize>) -> Primitive {
    let corners = [
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(0.5, 0.5, -0.5),
        Vec3::new(-0.5, 0.5, -0.5),
        Vec3::new(-0.5, -0.5, 0.5),
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(0.5, 0.5, 0.5),
        Vec3::new(-0.5, 0.5, 0.5),
    ];
    let quads = [
        [0u32, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut indices = Vec::new();
    for quad in quads {
        indices.extend_from_slice(&[quad[0], quad[1], quad[2], quad[0], quad[2], quad[3]]);
    }
    Primitive {
        positions: corners.to_vec(),
        indices,
        material,
        ..Default::default()
    }
}

fn cube_scene() -> ImportedScene {
    ImportedScene::single(
        "Cube",
        SourceFormat::Glb,
        ImportedMesh {
            name: "Cube".to_owned(),
            primitives: vec![cube_primitive(None)],
        },
    )
}

fn only_part(plan: &ImportPlan) -> &PlanPart {
    let [only] = &plan.root.children[..] else {
        panic!("one part, not {}", plan.root.children.len());
    };
    only.part.as_ref().expect("a part")
}

fn node(name: &str, transform: Mat4, mesh: Option<usize>, children: &[usize]) -> ImportedNode {
    ImportedNode {
        name: name.to_owned(),
        transform,
        mesh,
        skin: None,
        morph_weights: Vec::new(),
        children: children.to_vec(),
    }
}

fn sight_scene() -> ImportedScene {
    let mut scene = ImportedScene::new("Rifle", SourceFormat::Glb);
    let mut standing = cube_primitive(None);
    for position in &mut standing.positions {
        position.y += 0.5;
    }
    for (name, primitive) in [("Rail", cube_primitive(None)), ("Sight", standing)] {
        scene.meshes.push(ImportedMesh {
            name: name.to_owned(),
            primitives: vec![primitive],
        });
    }
    scene.nodes = vec![
        node("Rail", Mat4::IDENTITY, Some(0), &[1]),
        node(
            "Sight",
            Mat4::from_translation(Vec3::Y) * Mat4::from_quat(fold()),
            Some(1),
            &[],
        ),
    ];
    scene.roots = vec![0];
    scene
}

fn fold() -> Quat {
    Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
}

fn sight(plan: &ImportPlan) -> (&PlanNode, &PlanPart) {
    let sight = plan
        .root
        .children
        .iter()
        .find(|node| node.name == "Sight")
        .expect("the sight");
    let [mesh] = &sight.children[..] else {
        panic!("its mesh is in a group at its foot");
    };
    (sight, mesh.part.as_ref().expect("a part"))
}

#[test]
fn part_rotation_uses_file_origin() {
    let plan = plan(&sight_scene(), &ImportOptions::default()).expect("plans");
    assert_eq!((plan.root.name.as_str(), plan.report.parts), ("Rail", 2));
    let (foot, mesh) = sight(&plan);
    assert!(foot.position.abs_diff_eq(Vec3::Y, 1e-5));
    assert!(foot.rotation.angle_between(fold()) < 1e-3);
    assert!(mesh.position.abs_diff_eq(Vec3::new(-0.5, 1.0, 0.0), 1e-5));
}

#[test]
fn fit_and_up_axis_carry_pivots() {
    let mut scene = sight_scene();
    scene.up = UpAxis::Z;
    scene.nodes[1].transform = Mat4::from_translation(Vec3::Z);
    for position in &mut scene.meshes[1].primitives[0].positions {
        *position = Vec3::new(position.x, position.z, position.y);
    }
    let options = ImportOptions {
        fit: Some(5.0),
        ..Default::default()
    };
    let plan = plan(&scene, &options).expect("plans");
    assert!(
        plan.root.position.abs_diff_eq(Vec3::Y * -0.75, 1e-4),
        "{}",
        plan.root.position
    );
    let (foot, mesh) = sight(&plan);
    assert!(foot.position.abs_diff_eq(Vec3::Y * 1.25, 1e-4));
    assert!(mesh.position.abs_diff_eq(Vec3::Y * 2.25, 1e-4));
}

#[test]
fn pivot_group_generated_only_when_required() {
    let mut scene = sight_scene();
    let shape = |plan: &ImportPlan| -> Vec<(String, bool)> {
        plan.root
            .children
            .iter()
            .map(|node| (node.name.clone(), node.part.is_some()))
            .collect()
    };
    let flat = |second: &str| vec![("Mesh".to_owned(), true), (second.to_owned(), true)];

    scene.meshes[1].primitives[0] = cube_primitive(None);
    let centred = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(shape(&centred), flat("Sight"));

    scene = sight_scene();
    scene.nodes[1].transform = Mat4::IDENTITY;
    let shared = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(shape(&shared), flat("Sight"));

    let options = ImportOptions {
        anchored: false,
        ..Default::default()
    };
    let loose = plan(&sight_scene(), &options).expect("plans");
    assert_eq!(shape(&loose), flat("Sight"));
}

#[test]
fn skinned_mesh_ignores_node_position() {
    let mut scene = rigged_scene();
    scene.nodes[0].transform = Mat4::from_translation(Vec3::X * 5.0);
    for skeleton in [true, false] {
        let options = ImportOptions {
            skeleton,
            ..Default::default()
        };
        let plan = plan(&scene, &options).expect("plans");
        assert_eq!(plan.root.position, Vec3::ZERO);
        assert!(only_part(&plan).position.abs_diff_eq(Vec3::X, 1e-4));
    }
}

#[test]
fn colliders_disabled_leaves_none() {
    let mut scene = rigged_scene();
    scene.meshes.push(cube_scene().meshes.remove(0));
    scene.nodes.push(node("Base", Mat4::IDENTITY, Some(1), &[]));
    scene.roots.push(3);
    let solid = |plan: &ImportPlan| {
        let bones = &plan.skeleton.as_ref().expect("a skeleton").bones;
        parts(&plan.root)
            .iter()
            .filter(|(_, part)| part.can_collide)
            .count()
            + bones.iter().filter(|bone| bone.can_collide).count()
    };
    let with = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(solid(&with), 3, "the base and two bones");
    let options = ImportOptions {
        colliders: false,
        ..Default::default()
    };
    assert_eq!(solid(&plan(&scene, &options).expect("plans")), 0);

    scene.collision = Some(Box::new(cube_scene()));
    let plan = plan(&scene, &options).expect("plans");
    assert_eq!(solid(&plan), 0);
    assert!(
        plan.root
            .children
            .iter()
            .all(|node| node.name != "Collision")
    );
}

fn rigged_scene() -> ImportedScene {
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    let mut joints = Vec::new();
    let mut weights = Vec::new();
    for (slot, offset) in [(0u16, 0.0f32), (1, 1.0)] {
        let base = positions.len() as u32;
        let mut cube = cube_primitive(None);
        for position in &mut cube.positions {
            position.x += offset + 0.5;
        }
        for index in &cube.indices {
            indices.push(base + index);
        }
        for _ in &cube.positions {
            joints.push([slot, 0, 0, 0]);
            weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        positions.extend(cube.positions);
    }

    let mut scene = ImportedScene::new("Arm", SourceFormat::Glb);
    scene.meshes.push(ImportedMesh {
        name: "Arm".to_owned(),
        primitives: vec![Primitive {
            positions,
            indices,
            joints,
            weights,
            ..Default::default()
        }],
    });
    scene.nodes.push(ImportedNode {
        name: "Arm".to_owned(),
        transform: Mat4::IDENTITY,
        mesh: Some(0),
        skin: Some(0),
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.nodes.push(ImportedNode {
        name: "Upper".to_owned(),
        transform: Mat4::IDENTITY,
        mesh: None,
        skin: None,
        morph_weights: Vec::new(),
        children: vec![2],
    });
    scene.nodes.push(ImportedNode {
        name: "Lower".to_owned(),
        transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)),
        mesh: None,
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.roots = vec![0, 1];
    scene.skins.push(ImportedSkin {
        name: "Armature".to_owned(),
        joints: vec![1, 2],
        inverse_bind: vec![
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)),
        ],
    });
    scene
}

fn animated_arm() -> ImportedScene {
    use crate::scene::{ImportedAnimation, ImportedChannel, Interpolation};
    let mut scene = rigged_scene();
    let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    scene.animations.push(ImportedAnimation {
        name: "Reach".to_owned(),
        channels: vec![
            ImportedChannel {
                node: 1,
                path: ChannelPath::Translation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 1.0],
                values: vec![[0.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]],
            },
            ImportedChannel {
                node: 2,
                path: ChannelPath::Rotation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 1.0],
                values: vec![[0.0, 0.0, 0.0, 1.0], quarter.to_array()],
            },
        ],
    });
    scene
}

#[test]
fn animations_become_joint_space_clips() {
    let plan = plan(&animated_arm(), &ImportOptions::default()).expect("plans");
    assert_eq!(plan.report.animations, 1);
    let skeleton = plan.skeleton.as_ref().expect("a skeleton");
    let clip = &plan.clips[0];
    assert_eq!(clip.name, "Reach");
    assert!((clip.length - 1.0).abs() < 1e-5);
    assert_eq!(clip.times.len(), 2, "{:?}", clip.times);
    assert!(clip.moves_bone(skeleton.root), "the root bone rises");

    let rest = |bone: usize| (skeleton.bones[bone].pivot, skeleton.bones[bone].orientation);
    let key = |bone: usize| {
        clip.tracks
            .iter()
            .find(|track| track.bone == bone)
            .map_or((Vec3::ZERO, Quat::IDENTITY), |track| {
                *track.keys.last().unwrap()
            })
    };
    let upper = rigid_mul(rest(0), key(0));
    let lower = rigid_mul(
        rigid_mul(rigid_mul(upper, rigid_inverse(rest(0))), rest(1)),
        key(1),
    );
    let metre = WORLD_UNITS_PER_METRE;
    assert!(
        upper.0.distance(rest(0).0 + Vec3::Y * metre) < 1e-3,
        "the upper bone rose a metre: {:?} from {:?}",
        upper.0,
        rest(0).0
    );
    assert!(
        lower.0.distance(rest(1).0 + Vec3::Y * metre) < 1e-3,
        "the lower bone rides along: {:?}",
        lower.0
    );
    let turned = (lower.1 * rest(1).1.inverse()).to_axis_angle();
    assert!(
        (turned.1 - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
        "a quarter turn: {turned:?}"
    );
    assert!(turned.0.z.abs() > 0.99, "about Z: {turned:?}");
}

#[test]
fn scale_tracks_key_bone_stretch() {
    use crate::scene::{ImportedAnimation, ImportedChannel, Interpolation};
    let mut scene = rigged_scene();
    scene.animations.push(ImportedAnimation {
        name: "Grow".to_owned(),
        channels: vec![ImportedChannel {
            node: 1,
            path: ChannelPath::Scale,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![[1.0, 1.0, 1.0, 0.0], [2.0, 2.0, 2.0, 0.0]],
        }],
    });
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    assert!(
        plan.report
            .warnings
            .iter()
            .all(|warning| !warning.contains("scale")),
        "{:?}",
        plan.report.warnings
    );
    let clip = &plan.clips[0];
    let track = |bone: usize| clip.tracks.iter().find(|track| track.bone == bone);
    let upper = track(0).expect("the stretching bone has a track");
    assert_eq!(upper.scales.len(), clip.times.len());
    assert!(
        upper.scales[0].distance(Vec3::ONE) < 1e-4,
        "{:?}",
        upper.scales
    );
    assert!(
        upper.scales.last().unwrap().distance(Vec3::splat(2.0)) < 1e-4,
        "{:?}",
        upper.scales
    );
    let lower = track(1).expect("the bone below moves out");
    assert!(
        lower.scales.last().unwrap().distance(Vec3::splat(2.0)) < 1e-4,
        "it is scaled with its parent"
    );
    let metre = WORLD_UNITS_PER_METRE;
    assert!(
        lower.keys.last().unwrap().0.distance(Vec3::X * metre) < 1e-3 * metre,
        "a metre further out, at twice the length: {:?}",
        lower.keys.last()
    );
}

#[test]
fn animations_are_omitted_when_disabled() {
    let options = ImportOptions {
        animations: false,
        ..ImportOptions::default()
    };
    let plan = plan(&animated_arm(), &options).expect("plans");
    assert!(plan.clips.is_empty());
    assert_eq!(plan.report.animations, 0);
}

#[test]
fn cubic_and_step_channels_sample_between_keys() {
    use crate::scene::{ImportedChannel, Interpolation};
    let step = ImportedChannel {
        node: 0,
        path: ChannelPath::Translation,
        interpolation: Interpolation::Step,
        times: vec![0.0, 1.0],
        values: vec![[0.0; 4], [2.0, 0.0, 0.0, 0.0]],
    };
    assert_eq!(step.sample(0.99)[0], 0.0);
    assert_eq!(step.sample(1.0)[0], 2.0);
    let cubic = ImportedChannel {
        node: 0,
        path: ChannelPath::Translation,
        interpolation: Interpolation::CubicSpline,
        times: vec![0.0, 1.0],
        values: vec![
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
            [2.0, 0.0, 0.0, 0.0],
            [0.0; 4],
        ],
    };
    assert!((cubic.sample(0.5)[0] - 1.0).abs() < 1e-5);
    assert!(
        cubic.sample(0.1)[0] < 0.2 * 0.5,
        "eases out of the first key"
    );
}

fn parts(node: &PlanNode) -> Vec<(&str, &PlanPart)> {
    let mut out: Vec<_> = node
        .part
        .iter()
        .map(|part| (node.name.as_str(), part))
        .collect();
    out.extend(node.children.iter().flat_map(parts));
    out
}

fn skinned(plan: &ImportPlan) -> (&PlanPart, &PlanSkin) {
    let found: Vec<_> = parts(&plan.root)
        .into_iter()
        .filter_map(|(_, part)| Some((part, part.skin.as_ref()?)))
        .collect();
    assert_eq!(found.len(), 1, "one mesh is skinned");
    found[0]
}

#[test]
fn skinned_mesh_is_not_split_and_keeps_weights() {
    let plan = plan(&rigged_scene(), &ImportOptions::default()).expect("plans");
    let skeleton = plan.skeleton.as_ref().expect("the skeleton is imported");
    let names: Vec<_> = skeleton
        .bones
        .iter()
        .map(|b| (b.name.as_str(), b.parent))
        .collect();
    assert_eq!(names, [("Upper", None), ("Lower", Some(0))]);
    assert_eq!(skeleton.root, 0);
    assert_eq!(plan.report.bones, 2);

    let (part, skin) = skinned(&plan);
    assert_eq!(part.mesh.face_count(), 24, "two boxes of twelve triangles");
    assert!(!part.can_collide, "its bones collide for it");
    assert_eq!(part.mesh.vertex_count(), 16);
    assert_eq!(skin.weights.len(), 16);
    for (point, row) in part.mesh.positions.iter().zip(&skin.weights) {
        let [(bone, weight)] = row[..] else {
            panic!("each corner follows one bone: {row:?}");
        };
        assert_eq!(weight, 1.0);
        let x = point.x + part.position.x;
        match skeleton.bones[skin.bones[usize::from(bone)]].name.as_str() {
            "Upper" => assert!(x < 1.0 + 1e-4, "{x}"),
            _ => assert!(x > 1.0 - 1e-4, "{x}"),
        }
    }

    for (bone, middle) in skeleton.bones.iter().zip([0.5, 1.5]) {
        assert!(!bone.marker && bone.can_collide);
        assert!(bone.position.abs_diff_eq(Vec3::new(middle, 0.0, 0.0), 1e-4));
        assert!(bone.size.abs_diff_eq(Vec3::ONE, 1e-4));
    }
}

#[test]
fn skinned_mesh_keeps_file_normals() {
    let mut scene = rigged_scene();
    let primitive = &mut scene.meshes[0].primitives[0];
    let tilted = Vec3::new(0.6, 0.8, 0.0);
    primitive.normals = vec![tilted; primitive.positions.len()];
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let (part, _) = skinned(&plan);
    for corner in part.mesh.faces.iter().flat_map(|face| &face.corners) {
        assert!(corner.normal.expect("kept").abs_diff_eq(tilted, 1e-4));
    }
}

#[test]
fn skin_under_scaled_armature_keeps_size() {
    let mut scene = rigged_scene();
    for point in &mut scene.meshes[0].primitives[0].positions {
        *point *= 100.0;
    }
    scene.nodes.push(ImportedNode {
        name: "Armature".to_owned(),
        transform: Mat4::from_scale(Vec3::splat(0.01)),
        mesh: None,
        skin: None,
        morph_weights: Vec::new(),
        children: vec![1],
    });
    scene.roots = vec![0, 3];
    scene.nodes[2].transform = Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0));
    scene.skins[0].inverse_bind[1] = Mat4::from_translation(Vec3::new(-100.0, 0.0, 0.0));
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let (part, _) = skinned(&plan);
    assert!(
        part.size.abs_diff_eq(Vec3::new(2.0, 1.0, 1.0), 1e-3),
        "{}",
        part.size
    );
    let elbow = plan.skeleton.as_ref().unwrap().bones[1].pivot;
    assert!(elbow.abs_diff_eq(Vec3::X, 1e-4), "{elbow}");
}

#[test]
fn rigid_mesh_follows_parent_bone() {
    let mut scene = rigged_scene();
    scene.meshes.push(ImportedMesh {
        name: "Blade".to_owned(),
        primitives: vec![cube_primitive(None)],
    });
    scene.nodes.push(ImportedNode {
        name: "Sword".to_owned(),
        transform: Mat4::from_translation(Vec3::new(1.0, 2.0, 0.0)),
        mesh: Some(1),
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.nodes[2].children.push(3);
    scene.nodes[2].transform *= Mat4::from_rotation_z(0.7);
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let lower = &plan.skeleton.as_ref().unwrap().bones[1];
    let [sword] = &lower.held[..] else {
        panic!("the sword is on the lower arm: {:?}", lower.held.len());
    };
    assert_eq!(sword.name, "Sword");
    let part = sword.part.as_ref().unwrap();
    assert!(
        part.position.abs_diff_eq(Vec3::new(2.0, 2.0, 0.0), 1e-4),
        "{}",
        part.position
    );
    assert!(parts(&plan.root).iter().all(|(name, _)| *name != "Sword"));
}

#[test]
fn held_piece_keeps_grip() {
    let mut scene = rigged_scene();
    let mut blade = cube_primitive(None);
    for position in &mut blade.positions {
        position.y += 0.5;
    }
    scene.meshes.push(ImportedMesh {
        name: "Blade".to_owned(),
        primitives: vec![blade],
    });
    scene
        .nodes
        .push(node("Sword", Mat4::from_translation(Vec3::X), Some(1), &[]));
    scene.nodes[2].children.push(3);
    let held = |scene: &ImportedScene| {
        let plan = plan(scene, &ImportOptions::default()).expect("plans");
        plan.skeleton.unwrap().bones[1].held.clone()
    };
    let [sword] = &held(&scene)[..] else {
        panic!("one sword");
    };
    assert_eq!(sword.name, "Sword");
    assert!(sword.position.abs_diff_eq(Vec3::X * 2.0, 1e-4));
    let blade = sword.children[0].part.as_ref().expect("the blade");
    assert!(blade.anchored);
    assert!(blade.position.abs_diff_eq(Vec3::new(2.0, 0.5, 0.0), 1e-4));

    scene.nodes[3].transform = Mat4::IDENTITY;
    assert!(held(&scene)[0].part.is_some());
}

#[test]
fn duplicate_bone_names_are_made_unique() {
    let mut scene = rigged_scene();
    scene.nodes[2].name = "Upper".to_owned();
    scene.nodes[0].name = "Upper".to_owned();
    scene.nodes.push(ImportedNode {
        name: "Base".to_owned(),
        transform: Mat4::from_translation(Vec3::new(0.0, -3.0, 0.0)),
        mesh: Some(1),
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.meshes.push(ImportedMesh {
        name: "Base".to_owned(),
        primitives: vec![cube_primitive(None)],
    });
    scene.roots.push(3);
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let bones: Vec<_> = plan
        .skeleton
        .as_ref()
        .unwrap()
        .bones
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(bones, ["Upper", "Upper 2"]);
    let named: Vec<_> = parts(&plan.root)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(named, ["Upper Mesh", "Base"]);
}

#[test]
fn bone_limit_splits_skinned_mesh() {
    const COUNT: usize = 200;
    let mut scene = ImportedScene::new("Chain", SourceFormat::Glb);
    let mut primitive = Primitive::default();
    for link in 0..COUNT {
        let base = primitive.positions.len() as u32;
        let cube = cube_primitive(None);
        for point in &cube.positions {
            primitive
                .positions
                .push(*point + Vec3::X * 2.0 * link as f32);
            primitive.joints.push([link as u16, 0, 0, 0]);
            primitive.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        primitive
            .indices
            .extend(cube.indices.iter().map(|index| base + index));
        scene.nodes.push(ImportedNode {
            name: format!("Link{link}"),
            transform: Mat4::from_translation(Vec3::X * if link == 0 { 0.0 } else { 2.0 }),
            mesh: None,
            skin: None,
            morph_weights: Vec::new(),
            children: if link + 1 < COUNT {
                vec![link + 1]
            } else {
                Vec::new()
            },
        });
    }
    scene.meshes.push(ImportedMesh {
        name: "Chain".to_owned(),
        primitives: vec![primitive],
    });
    scene.nodes.push(ImportedNode {
        name: "Chain".to_owned(),
        transform: Mat4::IDENTITY,
        mesh: Some(0),
        skin: Some(0),
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.roots = vec![0, COUNT];
    scene.skins.push(ImportedSkin {
        name: "Chain".to_owned(),
        joints: (0..COUNT).collect(),
        inverse_bind: Vec::new(),
    });
    for (index, point) in scene.meshes[0].primitives[0]
        .positions
        .iter_mut()
        .enumerate()
    {
        point.x -= 2.0 * (index / 8) as f32;
    }
    for grouping in [Grouping::Faithful, Grouping::ByMaterial, Grouping::Single] {
        let options = ImportOptions {
            grouping,
            ..Default::default()
        };
        let plan = plan(&scene, &options).expect("plans");
        let skins: Vec<_> = parts(&plan.root)
            .into_iter()
            .map(|(_, part)| part.skin.as_ref().expect("skinned").bones.len())
            .collect();
        assert!(
            skins.len() >= 2 && skins.iter().all(|bones| *bones <= MAX_SKIN_BONES),
            "{skins:?}"
        );
        assert_eq!(skins.iter().sum::<usize>(), COUNT);
        assert_eq!(plan.report.triangles, COUNT * 12);
        assert!((plan.report.size.x - (2.0 * (COUNT - 1) as f32 + 1.0)).abs() < 0.01);
    }
}

#[test]
fn small_import_preserves_submillimeter_detail() {
    let mut scene = cube_scene();
    let primitive = &mut scene.meshes[0].primitives[0];
    for point in &mut primitive.positions {
        *point *= Vec3::new(0.04, 0.0005, 0.02);
    }
    let corner = primitive.positions[0];
    primitive.positions.push(corner);
    primitive.indices[0] = 8;
    let mesh_of = |options: &ImportOptions| {
        only_part(&plan(&scene, options).expect("plans"))
            .mesh
            .clone()
    };
    let kept = mesh_of(&ImportOptions::default());
    assert_eq!(kept.vertex_count(), 8, "the seam closes, the step stays");
    let coarse = ImportOptions {
        weld: Some(0.001),
        polygons: Polygons::Keep,
        ..Default::default()
    };
    assert_eq!(
        mesh_of(&coarse).vertex_count(),
        4,
        "a millimetre flattens it"
    );
}

#[test]
fn bone_pivot_is_joint() {
    let plan = plan(&rigged_scene(), &ImportOptions::default()).expect("plans");
    let skeleton = plan.skeleton.as_ref().expect("a skeleton");
    let expected = 1.0 * WORLD_UNITS_PER_METRE;
    assert!(
        (skeleton.bones[1].pivot.x - expected).abs() < 1e-3,
        "the elbow is at {}, not {expected}",
        skeleton.bones[1].pivot.x
    );
    assert!(skeleton.bones[0].pivot.abs_diff_eq(Vec3::ZERO, 1e-3));
    assert!(
        (skeleton.bones[1].position.x - skeleton.bones[1].pivot.x).abs() > 0.28,
        "the test is not measuring anything if the pivot and the part coincide"
    );
}

#[test]
fn skeleton_disabled_imports_geometry_with_warning() {
    let options = ImportOptions {
        skeleton: false,
        ..Default::default()
    };
    let plan = plan(&rigged_scene(), &options).expect("plans");
    assert!(plan.skeleton.is_none());
    assert_eq!(plan.report.bones, 0);
    assert!(plan.root.parts() >= 1, "the geometry still came in");
    assert!(
        plan.report
            .warnings
            .iter()
            .any(|warning| warning.contains("rigged")),
        "a dropped skeleton has to be said out loud: {:?}",
        plan.report.warnings
    );
}

#[test]
fn fit_scales_joints() {
    let options = ImportOptions {
        fit: Some(10.0),
        ..Default::default()
    };
    let plan = plan(&rigged_scene(), &options).expect("plans");
    let skeleton = plan.skeleton.as_ref().expect("a skeleton");
    let span = skeleton.bones[1].pivot.distance(skeleton.bones[0].pivot);
    assert!(
        (span - 5.0).abs() < 0.1,
        "the elbow is {span} metres along a ten-metre arm"
    );
}

#[test]
fn empty_bone_becomes_marker() {
    let mut scene = rigged_scene();
    scene.nodes.push(ImportedNode {
        name: "Tip".to_owned(),
        transform: Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)),
        mesh: None,
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.nodes[2].children.push(3);
    scene.skins[0].joints.push(3);
    scene.skins[0]
        .inverse_bind
        .push(Mat4::from_translation(Vec3::new(-2.0, 0.0, 0.0)));

    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let skeleton = plan.skeleton.as_ref().expect("a skeleton");
    assert_eq!(skeleton.bones.len(), 3);
    let tip = &skeleton.bones[2];
    assert!(
        tip.marker,
        "a bone with no weights has to stand in for itself"
    );
    assert!(tip.size.max_element() > 0.0);
    assert!(!tip.can_collide, "nothing is there to touch");

    let elbow = &skeleton.bones[1];
    assert!(!elbow.marker);
}

#[test]
fn non_finite_positions_rejected() {
    let mut scene = cube_scene();
    scene.meshes[0].primitives[0].positions[0].x = f32::INFINITY;
    let error = plan(&scene, &ImportOptions::default()).expect_err("refused");
    assert!(error.to_string().contains("finite"), "{error}");
}

#[test]
fn polygons_keep_preserves_triangles() {
    let options = ImportOptions {
        polygons: Polygons::Keep,
        ..Default::default()
    };
    let plan = plan(&cube_scene(), &options).expect("plans");
    assert_eq!(only_part(&plan).mesh.face_count(), 12);
    assert_eq!(plan.report.rebuilt, (0, 0));
}

#[test]
fn fit_scales_longest_axis() {
    let options = ImportOptions {
        fit: Some(10.0),
        ..Default::default()
    };
    let plan = plan(&cube_scene(), &options).expect("plans");
    let size = only_part(&plan).size;
    assert!((size.max_element() - 10.0).abs() < 1e-3, "{size:?}");
}

#[test]
fn z_up_import_converts_to_y_up() {
    let mut scene = ImportedScene::single(
        "Tall",
        SourceFormat::Obj,
        ImportedMesh {
            name: "Tall".to_owned(),
            primitives: vec![{
                let mut primitive = cube_primitive(None);
                for position in &mut primitive.positions {
                    position.z *= 4.0;
                }
                primitive
            }],
        },
    );
    scene.up = UpAxis::Z;
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let size = only_part(&plan).size;
    assert!(
        size.y > size.x && size.y > size.z,
        "the tall axis should be Y after the turn, got {size:?}"
    );
}

#[test]
fn part_centred_on_mesh_at_file_position() {
    let mut scene = cube_scene();
    for position in &mut scene.meshes[0].primitives[0].positions {
        position.x += 10.0;
    }
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let part = only_part(&plan);
    assert!(
        (part.position.x - 10.0 * WORLD_UNITS_PER_METRE).abs() < 1e-2,
        "{:?}",
        part.position
    );
    let (min, max) = part.mesh.bounds().expect("bounds");
    assert!(
        (min + max).length() < 1e-3,
        "the mesh should sit on the part's own origin, got {min:?}..{max:?}"
    );
}

#[test]
fn multi_material_node_becomes_model() {
    let mut scene = ImportedScene::single(
        "Crate",
        SourceFormat::Glb,
        ImportedMesh {
            name: "Crate".to_owned(),
            primitives: vec![cube_primitive(Some(0)), {
                let mut second = cube_primitive(Some(1));
                for position in &mut second.positions {
                    position.x += 2.0;
                }
                second
            }],
        },
    );
    scene.materials = vec![
        ImportedMaterial {
            name: "Wood".to_owned(),
            base_color: [0.5, 0.3, 0.1, 1.0],
            ..Default::default()
        },
        ImportedMaterial {
            name: "Glass".to_owned(),
            base_color: [0.8, 0.9, 1.0, 0.25],
            ..Default::default()
        },
    ];
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    assert!(
        plan.root.part.is_none(),
        "two parts want a model around them"
    );
    assert_eq!(plan.root.children.len(), 2);
    assert_eq!(plan.root.children[0].name, "Wood");
    assert_eq!(plan.root.children[1].name, "Glass");
    let glass = plan.root.children[1].part.as_ref().expect("part");
    assert!(
        (glass.transparency - 0.75).abs() < 1e-3,
        "alpha becomes transparency, got {}",
        glass.transparency
    );
}

#[test]
fn group_by_material_flattens() {
    let mut scene = ImportedScene::new("Kit", SourceFormat::Glb);
    scene.materials = vec![
        ImportedMaterial {
            name: "Wood".to_owned(),
            ..Default::default()
        },
        ImportedMaterial {
            name: "Metal".to_owned(),
            ..Default::default()
        },
    ];
    for index in 0..4 {
        scene.meshes.push(ImportedMesh {
            name: format!("Piece{index}"),
            primitives: vec![{
                let mut primitive = cube_primitive(Some(index % 2));
                for position in &mut primitive.positions {
                    position.x += index as f32 * 2.0;
                }
                primitive
            }],
        });
        scene.nodes.push(ImportedNode {
            name: format!("Piece{index}"),
            transform: Mat4::IDENTITY,
            mesh: Some(index),
            skin: None,
            morph_weights: Vec::new(),
            children: Vec::new(),
        });
        scene.roots.push(index);
    }

    let faithful = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(faithful.report.parts, 4);

    let options = ImportOptions {
        grouping: Grouping::ByMaterial,
        ..Default::default()
    };
    let by_material = plan(&scene, &options).expect("plans");
    assert_eq!(by_material.report.parts, 2);
    assert_eq!(by_material.root.children[0].name, "Wood");
    assert_eq!(by_material.root.children[1].name, "Metal");

    let options = ImportOptions {
        grouping: Grouping::Single,
        ..Default::default()
    };
    let single = plan(&scene, &options).expect("plans");
    assert_eq!(
        single.report.parts, 2,
        "one model preserves both material slots"
    );
    assert_eq!(single.report.faces, 24);
    assert!(single.root.part.is_none());
    assert_eq!(single.root.children.len(), 2);
}

#[test]
fn node_rotation_applied_to_part() {
    let mut scene = cube_scene();
    let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
    scene.nodes[0].transform = Mat4::from_quat(turn);
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let part = only_part(&plan);
    assert!(
        part.rotation.angle_between(turn) < 1e-3,
        "the turn belongs on the part, got {:?}",
        part.rotation
    );
    let size = part.size;
    assert!((size.x - size.z).abs() < 1e-2, "{size:?}");
}

#[test]
fn part_name_uses_node_then_mesh() {
    let mut scene = cube_scene();
    scene.nodes[0].name = "Crate".to_owned();
    scene.meshes[0].name = "Cube".to_owned();
    let named = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(named.root.name, "Crate", "the object name wins");

    scene.nodes[0].name = String::new();
    let unnamed = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(
        unnamed.root.name, "Cube",
        "an unnamed node borrows its mesh's"
    );
}

#[test]
fn rotated_offset_part_position_is_correct() {
    let mut scene = cube_scene();
    scene.nodes[0].transform =
        Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2) * Mat4::from_translation(Vec3::X * 10.0);
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let part = only_part(&plan);
    let expected = Vec3::new(0.0, 0.0, -10.0) * WORLD_UNITS_PER_METRE;
    assert!(
        part.position.distance(expected) < 1e-2,
        "expected {expected:?}, got {:?}",
        part.position
    );
    let (min, max) = part.mesh.bounds().expect("bounds");
    let world_centre = part.position + part.rotation * ((min + max) * 0.5);
    assert!(world_centre.distance(expected) < 1e-2, "{world_centre:?}");
}

#[test]
fn z_up_file_parts_unrotated() {
    let mut scene = cube_scene();
    scene.up = UpAxis::Z;
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let part = only_part(&plan);
    assert!(
        part.rotation.angle_between(Quat::IDENTITY) < 1e-3,
        "the up-axis turn belongs in the geometry, not on the part: {:?}",
        part.rotation
    );
}

#[test]
fn non_uniform_scale_under_rotation_decomposes() {
    let mut scene = cube_scene();
    scene.nodes[0].transform =
        Mat4::from_rotation_y(0.7) * Mat4::from_scale(Vec3::new(1.0, 3.0, 1.0));
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let size = only_part(&plan).size;
    assert!(size.y > size.x * 2.0, "the stretch survives: {size:?}");
}

#[test]
fn report_summary_describes_import() {
    let plan = plan(&cube_scene(), &ImportOptions::default()).expect("plans");
    let summary = plan.report.summary();
    assert!(summary.contains("glTF"), "{summary}");
    assert!(summary.contains("1 part"), "{summary}");
}

#[test]
fn report_warns_on_averaged_textures() {
    let mut scene = cube_scene();
    scene.materials = vec![ImportedMaterial {
        name: "Brick".to_owned(),
        texture_average: Some([0.5, 0.4, 0.3, 1.0]),
        texture_name: Some("brick.png".to_owned()),
        ..Default::default()
    }];
    scene.meshes[0].primitives[0].material = Some(0);

    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    assert!(
        plan.report
            .warnings
            .iter()
            .any(|warning| warning.contains("brick.png") && warning.contains("average")),
        "{:?}",
        plan.report.warnings
    );
}

#[test]
fn environment_map_aligns_sun_with_scene() {
    use crate::scene::{ImportedEnvironment, ImportedLight, LightKind};
    let mut scene = crate::read_bytes(
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        SourceFormat::Obj,
        None,
        "tri",
    )
    .expect("reads");
    scene.up = crate::scene::UpAxis::Y;
    let toward_sun = Vec3::new(0.6, 0.6, 0.53).normalize();
    scene.nodes.push(crate::scene::ImportedNode {
        name: "Sun".into(),
        transform: Mat4::from_quat(Quat::from_rotation_arc(Vec3::NEG_Y, -toward_sun)),
        ..Default::default()
    });
    let node = scene.nodes.len() - 1;
    scene.roots.push(node);
    scene.lights.push(ImportedLight {
        name: "Sun".into(),
        node,
        kind: LightKind::Directional,
        color: [1.0; 3],
        intensity: 1.0,
        range: None,
        shadows: true,
        direction: Vec3::NEG_Y,
    });
    let map_sun = Vec3::new(-0.7, 0.4, 0.2).normalize();
    let hdr = asterune_testkit::scratch_path("sun.hdr");
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_pixel(8, 4, image::Rgb([1.0; 3])))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Hdr,
        )
        .expect("encodes");
    std::fs::write(&hdr, bytes).expect("written");
    scene.environment = Some(ImportedEnvironment {
        path: hdr.clone(),
        intensity: 1.0,
        explicit: true,
        sky_level: 1.0,
        sun: Some(map_sun),
    });
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let sun = plan.sun.expect("a sun");
    assert!(
        sun.direction.angle_between(toward_sun) < 1e-3,
        "{} vs {toward_sun} (up {:?})",
        sun.direction,
        scene.up
    );
    let environment = plan.environment.expect("the map");
    let turned = Quat::from_rotation_y(environment.rotation.to_radians()) * map_sun;
    let azimuth = |d: Vec3| d.x.atan2(-d.z);
    let apart = (azimuth(turned) - azimuth(toward_sun)).rem_euclid(std::f32::consts::TAU);
    assert!(
        apart.min(std::f32::consts::TAU - apart) < 1e-3,
        "{turned} vs {toward_sun}"
    );
    let _ = std::fs::remove_file(hdr);
}

#[test]
fn import_filters_disabled_lights_and_fits_area_lights() {
    use crate::scene::{ImportedCamera, ImportedLight, LightKind};
    let mut scene = cube_scene();
    scene.nodes.push(ImportedNode {
        transform: Mat4::from_translation(Vec3::splat(10.0)),
        ..Default::default()
    });
    let inactive = scene.nodes.len() - 1;
    let light = ImportedLight {
        name: "Area".into(),
        node: 0,
        kind: LightKind::Area {
            width: 2.0,
            height: 4.0,
        },
        color: [1.0; 3],
        intensity: 1.0,
        range: Some(10.0),
        shadows: true,
        direction: Vec3::NEG_Z,
    };
    scene.lights = vec![
        light.clone(),
        ImportedLight {
            intensity: 0.0,
            ..light.clone()
        },
        ImportedLight {
            node: inactive,
            kind: LightKind::Directional,
            ..light
        },
    ];
    scene.cameras.push(ImportedCamera {
        name: "Inactive".into(),
        node: inactive,
        fov: 60.0,
        forward: Vec3::NEG_Z,
        up: Vec3::Y,
    });
    let original = plan(&scene, &Default::default()).unwrap();
    assert_eq!(original.lights.len(), 1);
    assert!(original.sun.is_none() && original.cameras.is_empty());
    let fitted = plan(
        &scene,
        &ImportOptions {
            fit: Some(original.report.size.max_element() * 0.5),
            ..Default::default()
        },
    )
    .unwrap();
    let (
        PlanLightKind::Area {
            width: w0,
            height: h0,
        },
        PlanLightKind::Area {
            width: w1,
            height: h1,
        },
    ) = (original.lights[0].kind, fitted.lights[0].kind)
    else {
        panic!("area lights")
    };
    assert!((w1 - w0 * 0.5).abs() < 1e-4);
    assert!((h1 - h0 * 0.5).abs() < 1e-4);
    assert!((fitted.lights[0].range - original.lights[0].range * 0.5).abs() < 1e-4);
}

#[test]
fn surface_light_budget_and_zero_scale_are_respected() {
    let mut scene = cube_scene();
    scene.materials = vec![ImportedMaterial {
        emissive: [1.0; 3],
        emissive_average: Some([1.0; 3]),
        ..Default::default()
    }];
    for primitive in &mut scene.meshes[0].primitives {
        primitive.material = Some(0);
    }
    for position in [Vec3::splat(-10000.0), Vec3::splat(10000.0)] {
        scene.nodes.push(ImportedNode {
            mesh: Some(0),
            transform: Mat4::from_translation(position),
            ..Default::default()
        });
        scene.roots.push(scene.nodes.len() - 1);
    }
    for (budget, scale, expected) in [(1, 1.0, 1), (0, 1.0, 0), (160, 0.0, 0)] {
        let planned = plan(
            &scene,
            &ImportOptions {
                max_surface_lights: Some(budget),
                emissive_light_scale: scale,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(planned.report.surface_lights, expected);
    }
    assert!(
        plan(
            &scene,
            &ImportOptions {
                emissive_light_scale: f32::NAN,
                ..Default::default()
            }
        )
        .is_err()
    );
}

#[test]
fn surface_light_budget_keeps_strongest_emitter_before_clamping() {
    let mut scene = cube_scene();
    scene.materials = vec![ImportedMaterial {
        emissive: [1.0; 3],
        emissive_average: Some([1.0; 3]),
        ..Default::default()
    }];
    scene.meshes[0].primitives[0].material = Some(0);
    scene.nodes[0].transform = Mat4::from_scale_rotation_translation(
        Vec3::splat(0.5),
        Quat::IDENTITY,
        Vec3::splat(-10000.0),
    );
    scene.nodes.push(ImportedNode {
        mesh: Some(0),
        transform: Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            Quat::IDENTITY,
            Vec3::splat(10000.0),
        ),
        ..Default::default()
    });
    scene.roots.push(1);
    let plan = plan(
        &scene,
        &ImportOptions {
            max_surface_lights: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(plan.lights.len(), 1);
    assert!(
        plan.lights[0].position.x > 0.0,
        "the larger lamp should win even when both reach the brightness cap"
    );
}

#[test]
fn triangle_budget_counts_every_placed_instance() {
    let mut scene = cube_scene();
    scene.nodes.push(ImportedNode {
        mesh: Some(0),
        ..Default::default()
    });
    scene.roots.push(1);
    let error = plan(
        &scene,
        &ImportOptions {
            max_triangles: scene.triangle_count(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("limit:"));
}

#[test]
fn dim_file_lights_keep_brightness_ratios_and_small_ranges() {
    let mut scene = cube_scene();
    for intensity in [1.0, 0.0001] {
        scene.lights.push(crate::ImportedLight {
            name: "Lamp".into(),
            node: 0,
            kind: crate::LightKind::Point,
            color: [1.0; 3],
            intensity,
            range: Some(0.05),
            shadows: false,
            direction: Vec3::NEG_Z,
        });
    }
    let plan = plan(&scene, &Default::default()).unwrap();
    assert!((plan.lights[1].brightness / plan.lights[0].brightness - 0.0001).abs() < 1e-7);
    assert!((plan.lights[0].range - 0.05 * WORLD_UNITS_PER_METRE).abs() < 1e-5);
}

#[test]
fn disabled_environment_does_not_create_sun() {
    let path = asterune_testkit::scratch_path("disabled-environment.hdr");
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::Rgb32FImage::from_pixel(8, 4, image::Rgb([1.0; 3]))
        .write_to(&mut bytes, image::ImageFormat::Hdr)
        .unwrap();
    std::fs::write(&path, bytes.into_inner()).unwrap();
    let mut scene = cube_scene();
    scene.materials.push(ImportedMaterial {
        emissive: [1.0; 3],
        emissive_average: Some([1.0; 3]),
        ..Default::default()
    });
    scene.meshes[0].primitives[0].material = Some(0);
    scene.environment = Some(crate::ImportedEnvironment {
        path: path.clone(),
        intensity: 0.0,
        explicit: true,
        sky_level: 1.0,
        sun: Some(Vec3::Y),
    });
    let disabled = plan(&scene, &Default::default()).unwrap();
    assert_eq!(disabled.environment.unwrap().brightness, 0.0);
    assert!(disabled.sun.is_none());
    scene.environment.as_mut().unwrap().intensity = 1.0;
    let enabled = plan(&scene, &Default::default()).unwrap();
    assert!(enabled.sun.is_some());
    assert!(
        enabled.report.surface_lights > 0,
        "an HDR background must not switch off an interior's lamps"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn invalid_material_and_environment_data_are_rejected() {
    let mut scene = cube_scene();
    scene.materials.push(ImportedMaterial {
        emissive_average: Some([f32::NAN; 3]),
        ..Default::default()
    });
    assert!(
        plan(&scene, &Default::default())
            .unwrap_err()
            .to_string()
            .contains("material")
    );
    scene.materials.clear();
    scene.environment = Some(crate::scene::ImportedEnvironment {
        path: "unused.hdr".into(),
        intensity: 1.0,
        explicit: false,
        sky_level: 0.0,
        sun: None,
    });
    assert!(
        plan(&scene, &Default::default())
            .unwrap_err()
            .to_string()
            .contains("environment")
    );
}

fn mouth() -> ImportedScene {
    let lip = |side: f32| {
        [
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.5, side, 0.0),
        ]
    };
    let mut scene = cube_scene();
    scene.meshes[0].primitives = vec![Primitive {
        positions: [lip(1.0), lip(-1.0)].concat(),
        indices: vec![0, 1, 2, 3, 5, 4],
        morphs: vec![
            ImportedMorph {
                name: "Still".to_owned(),
                deltas: vec![Vec3::ZERO; 6],
                weight: 1.0,
            },
            ImportedMorph {
                name: "Open".to_owned(),
                deltas: [[Vec3::ZERO; 3], [Vec3::Y * -0.5; 3]].concat(),
                weight: 0.25,
            },
        ],
        ..Default::default()
    }];
    scene
}

fn moved(part: &PlanPart, name: &str) -> Vec<(Vec3, Vec3)> {
    let morph = part
        .morphs
        .iter()
        .find(|morph| morph.name == name)
        .unwrap_or_else(|| panic!("no {name}"));
    assert_eq!(morph.deltas.len(), part.mesh.positions.len());
    part.mesh
        .positions
        .iter()
        .zip(&morph.deltas)
        .map(|(at, delta)| (part.position + part.rotation * *at, part.rotation * *delta))
        .collect()
}

#[test]
fn morph_deltas_prevent_vertex_welding() {
    let plan = plan(&mouth(), &ImportOptions::default()).expect("plans");
    let part = only_part(&plan);
    let names: Vec<_> = part.morphs.iter().map(|morph| &morph.name).collect();
    assert_eq!(names, ["Open"], "a target that moves nothing is left out");
    assert_eq!(part.morphs[0].weight, 0.25);
    let corners = moved(part, "Open");
    assert_eq!(corners.len(), 6, "both lips keep their own corners");
    for (_, delta) in &corners {
        assert!(*delta == Vec3::ZERO || delta.abs_diff_eq(Vec3::Y * -0.5, 1e-5));
    }
    assert_eq!(
        corners
            .iter()
            .filter(|(_, delta)| *delta != Vec3::ZERO)
            .count(),
        3
    );
}

#[test]
fn node_morph_weights_override_mesh_defaults() {
    let mut scene = mouth();
    scene.nodes[0].morph_weights = vec![0.0, 0.75];
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    assert_eq!(only_part(&plan).morphs[0].weight, 0.75);
}

#[test]
fn fit_scales_morphs() {
    let options = ImportOptions {
        fit: Some(4.0),
        ..Default::default()
    };
    let plan = plan(&mouth(), &options).expect("plans");
    let corners = moved(only_part(&plan), "Open");
    let furthest = corners
        .iter()
        .map(|(_, delta)| delta.length())
        .fold(0.0, f32::max);
    assert!((furthest - 1.0).abs() < 1e-4, "{furthest}");
}

#[test]
fn grouped_meshes_share_morphs_by_name() {
    let mut scene = mouth();
    let turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    scene.nodes.push(ImportedNode {
        name: "Turned".to_owned(),
        transform: Mat4::from_rotation_translation(turn, Vec3::X * 4.0),
        mesh: Some(0),
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.roots.push(1);
    scene.meshes.push(ImportedMesh {
        name: "Plain".to_owned(),
        primitives: vec![cube_primitive(None)],
    });
    scene.nodes.push(ImportedNode {
        name: "Plain".to_owned(),
        transform: Mat4::from_translation(Vec3::X * 9.0),
        mesh: Some(1),
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.roots.push(2);
    let options = ImportOptions {
        grouping: Grouping::Single,
        ..Default::default()
    };
    let plan = plan(&scene, &options).expect("plans");
    let part = only_part(&plan);
    assert_eq!(part.morphs.len(), 1);
    let corners = moved(part, "Open");
    let far = corners.iter().map(|(at, _)| at.x).fold(f32::MIN, f32::max) - 9.5;
    let mut seen = [0; 2];
    for (at, delta) in corners {
        let x = at.x - far;
        if delta == Vec3::ZERO {
            continue;
        }
        let (mouth, wanted) = if x < 2.0 {
            (0, Vec3::Y * -0.5)
        } else {
            (1, Vec3::X * 0.5)
        };
        assert!(x < 8.0, "the cube does not move");
        assert!(delta.abs_diff_eq(wanted, 1e-4), "{x}: {delta}");
        seen[mouth] += 1;
    }
    assert_eq!(seen, [3, 3]);
}

#[test]
fn skinned_meshes_keep_morphs() {
    let mut scene = rigged_scene();
    let primitive = &mut scene.meshes[0].primitives[0];
    let deltas = primitive
        .positions
        .iter()
        .map(|at| {
            if at.x > 1.0 {
                Vec3::Y * at.y
            } else {
                Vec3::ZERO
            }
        })
        .collect();
    primitive.morphs = vec![ImportedMorph {
        name: "Swell".to_owned(),
        deltas,
        weight: 0.0,
    }];
    let plan = plan(&scene, &ImportOptions::default()).expect("plans");
    let (part, _) = skinned(&plan);
    let corners = moved(part, "Swell");
    assert!(corners.iter().any(|(_, delta)| *delta != Vec3::ZERO));
    for (at, delta) in corners {
        let lower = at.x > 1.25;
        let wanted = if lower { Vec3::Y * at.y } else { Vec3::ZERO };
        if !(0.75..=1.25).contains(&at.x) {
            assert!(delta.abs_diff_eq(wanted, 1e-4), "{at}: {delta}");
        }
    }
}
