//! Hand meshes are the WebXR generic hands (MIT).

mod model;

use std::path::PathBuf;

use asterune_game_core::instance::geometry::deform::SkinBone;
use asterune_game_core::instance::object::{
    BuiltinComponent, Geometry, GeometrySource, ObjectComponent, Pose, Renderable, TrackedPose,
};
use asterune_game_core::instance::{
    ClassId, EditableMesh, GeometryComponent, InstanceArena, InstanceComponent, InstanceId,
};
use glam::{Quat, Vec3};

use model::{HandModel, JOINTS, NAMES};

fn linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn object(
    arena: &mut InstanceArena,
    name: &str,
    parent: Option<InstanceId>,
    local: Pose,
    components: Vec<BuiltinComponent>,
) -> InstanceId {
    let id = arena.allocate(
        ClassId::Object,
        name,
        InstanceComponent::Object(ObjectComponent::default()),
    );
    arena
        .set_unique_id(id, Some(asterune_game_core::instance::fresh_unique_id()))
        .expect("a fresh id");
    for component in components {
        arena
            .add_builtin(id, component)
            .expect("a component the Object takes");
    }
    if let Some(parent) = parent {
        arena.set_parent(id, Some(parent)).expect("a parent");
    }
    arena.set_local_frame(id, local);
    id
}

fn skinned(model: &HandModel, centre: Vec3) -> GeometryComponent {
    let mut mesh = EditableMesh::with_capacity(model.vertices.len(), model.indices.len() / 3);
    mesh.smooth_angle = 180.0;
    for vertex in &model.vertices {
        mesh.add_vertex(vertex.position - centre);
    }
    for triangle in model.indices.as_chunks::<3>().0 {
        let face = mesh.add_face(triangle);
        if let Some(face) = mesh.faces.get_mut(face) {
            face.smooth = true;
        }
    }
    let mut held = GeometryComponent::from_mesh(mesh);
    let deformation = held.deformation_mut();
    deformation.bones = (0..JOINTS)
        .map(|joint| {
            let (position, rotation) = model.rest()[joint];
            SkinBone {
                name: NAMES[joint].to_owned(),
                rest_position: position - centre,
                rest_rotation: rotation,
            }
        })
        .collect();
    for (slot, vertex) in model.vertices.iter().enumerate() {
        let weights: Vec<(u8, f32)> = (0..4)
            .filter(|corner| vertex.weights[*corner] > 0.0)
            .map(|corner| (vertex.joints[corner], vertex.weights[corner]))
            .collect();
        deformation.set_vertex_weights(slot, &weights);
    }
    held
}

fn main() {
    let package =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine/packages/asterune/vr");
    let _ = std::fs::remove_dir_all(package.join("blobs"));
    let _ = std::fs::remove_dir_all(package.join("scenes/Hands"));
    let color = asterune_game_core::vr::DEFAULT_HAND_COLOR.map(linear);
    for (side, file, source) in [
        ("Left", "hand-left.glb", 1u8),
        ("Right", "hand-right.glb", 2),
    ] {
        let bytes = std::fs::read(package.join("art").join(file)).expect("the hand's art");
        let model = HandModel::read(&bytes).expect("the hand reads");
        let (low, high) = model
            .vertices
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(low, high), vertex| {
                (low.min(vertex.position), high.max(vertex.position))
            });
        let centre = (low + high) * 0.5;
        let mut arena = InstanceArena::new();
        let hand = object(
            &mut arena,
            &format!("{side}Hand"),
            None,
            Pose::IDENTITY,
            vec![BuiltinComponent::TrackedPose(TrackedPose {
                stamp: 0,
                source,
            })],
        );
        let held = skinned(&model, centre);
        let look = Renderable {
            color: [color[0], color[1], color[2], 1.0],
            cast_shadow: false,
            material_variant: Some("VRHand".into()),
            ..Renderable::default()
        };
        let geometry = Geometry {
            stamp: 0,
            size: held.extent(),
            source: GeometrySource::Mesh(Box::new(held)),
        };
        let mesh = object(
            &mut arena,
            "Mesh",
            Some(hand),
            Pose::new(centre, Quat::IDENTITY),
            vec![
                BuiltinComponent::Geometry(geometry),
                BuiltinComponent::Renderable(look),
            ],
        );
        for joint in 0..JOINTS {
            let (position, rotation) = model.rest()[joint];
            object(
                &mut arena,
                NAMES[joint],
                Some(mesh),
                Pose::new(position - centre, rotation),
                Vec::new(),
            );
        }
        let key = format!("Hands/{side}");
        if let Err(error) =
            asterune_game_core::layout::make_scene(&package, &key, &arena, hand, &|_| None)
            && !package.join("scenes").join(format!("{key}.json")).is_file()
        {
            panic!("the scene writes: {error:?}");
        }
        let template =
            asterune_game_core::layout::read_package_scene(&package, "@asterune/vr", &key)
                .expect("the package reads its scene back");
        let nodes = template.arena.walk_descendants(template.root).count() + 1;
        assert_eq!(nodes, 2 + JOINTS, "the hand, its mesh and its bones");
        println!(
            "wrote @asterune/vr:{key}: {} vertices, {} triangles",
            model.vertices.len(),
            model.indices.len() / 3
        );
    }
}
