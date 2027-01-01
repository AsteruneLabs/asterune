use std::path::PathBuf;
use std::sync::Arc;

use asterune_game_core::blobs::{BlobStore, MemoryBlobs};
use asterune_game_core::instance::geometry::deform::SkinBone;
use asterune_game_core::instance::object::{ComponentKind, Geometry, GeometrySource, Pose};
use asterune_game_core::instance::{EditableMesh, GeometryComponent};
use asterune_game_core::serialize::json::save_json_file;
use glam::{Mat4, Quat, Vec3};

fn surface(
    primitive: &gltf::Primitive,
    buffers: &[gltf::buffer::Data],
    bones: &[SkinBone],
) -> (GeometryComponent, Vec3) {
    let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
    let positions: Vec<_> = reader.read_positions().unwrap().map(Vec3::from).collect();
    let normals: Vec<_> = reader.read_normals().unwrap().map(Vec3::from).collect();
    let indices: Vec<_> = reader.read_indices().unwrap().into_u32().collect();
    let (low, high) = positions
        .iter()
        .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| {
            (lo.min(p), hi.max(p))
        });
    let centre = (low + high) * 0.5;
    let mut mesh = EditableMesh::with_capacity(positions.len(), indices.len() / 3);
    for position in positions {
        mesh.add_vertex(position - centre);
    }
    for triangle in indices.as_chunks::<3>().0 {
        let face = mesh.add_face(triangle);
        mesh.set_face_normals(face, Some(&triangle.map(|i| normals[i as usize])));
    }
    let mut held = GeometryComponent::from_mesh(mesh);
    let skin = held.deformation_mut();
    skin.bones = bones.to_vec();
    for bone in &mut skin.bones {
        bone.rest_position -= centre;
    }
    let joints = reader.read_joints(0).unwrap().into_u16();
    let weights = reader.read_weights(0).unwrap().into_f32();
    for (slot, (ids, row)) in joints.zip(weights).enumerate() {
        skin.set_vertex_weights(
            slot,
            &std::array::from_fn::<_, 4, _>(|i| (ids[i] as u8, row[i])),
        );
    }
    (held, centre)
}

fn main() {
    let package =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine/packages/asterune/character");
    let (document, buffers, _) = gltf::import(package.join("art/default-rig.glb")).unwrap();
    let template =
        asterune_game_core::layout::read_package_scene(&package, "@asterune/character", "Body")
            .unwrap();
    let template = Arc::try_unwrap(template).unwrap();
    let (mut arena, body) = (template.arena, template.root);
    let root = arena.find_first_child(body, "RootPart", false).unwrap();
    let root_position = arena.world_pose(root).unwrap().position;
    let skin = document.skins().next().unwrap();
    let bind = skin
        .reader(|buffer| Some(&buffers[buffer.index()]))
        .read_inverse_bind_matrices()
        .unwrap();
    let bones: Vec<_> = skin
        .joints()
        .zip(bind)
        .map(|(node, matrix)| {
            let name = node.name().unwrap();
            let id = arena.find_first_child(body, name, false).unwrap();
            let (_, rest_rotation, rest_position) = Mat4::from_cols_array_2d(&matrix)
                .inverse()
                .to_scale_rotation_translation();
            let pose = arena.world_pose(id).unwrap();
            assert!(
                pose.position.abs_diff_eq(rest_position, 1e-5)
                    && pose.rotation.abs_diff_eq(rest_rotation, 1e-5),
                "{name} is out of bind pose"
            );
            SkinBone {
                name: name.to_owned(),
                rest_position,
                rest_rotation,
            }
        })
        .collect();

    for primitive in document.meshes().next().unwrap().primitives() {
        let material = primitive.material();
        let id = arena
            .find_first_child(root, material.name().unwrap(), false)
            .unwrap();
        let (held, centre) = surface(&primitive, &buffers, &bones);
        arena.set_local_frame(id, Pose::new(centre - root_position, Quat::IDENTITY));
        arena
            .edit_builtin(id, ComponentKind::Geometry, |object| {
                object.geometry = Some(Geometry {
                    stamp: 0,
                    size: held.extent(),
                    source: GeometrySource::Mesh(Box::new(held)),
                });
            })
            .unwrap();
        arena
            .edit_builtin(id, ComponentKind::Renderable, |object| {
                object.renderable.as_mut().unwrap().color =
                    material.pbr_metallic_roughness().base_color_factor();
            })
            .unwrap();
    }
    let mut blobs = MemoryBlobs::default();
    let scene = save_json_file(&mut arena, body, "Body", &mut blobs).unwrap();
    let store = BlobStore::of_project(&package);
    for ((kind, _), bytes) in blobs.0 {
        store.write(kind, &bytes).unwrap();
    }
    std::fs::write(package.join("scenes/Body.json"), scene).unwrap();
}
