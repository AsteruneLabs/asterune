use glam::{Vec2, Vec3};

use crate::mesh::{EdgeMap, EditableMesh};
use crate::primitive::{Shape, part_mesh};
use crate::{BooleanOp, boolean};

const EVERY_SHAPE: [Shape; 8] = [
    Shape::Block,
    Shape::Ball,
    Shape::Cylinder,
    Shape::Wedge,
    Shape::InvertedWedge,
    Shape::CornerWedge,
    Shape::Prism,
    Shape::Pyramid,
];

fn closed(mesh: &EditableMesh) -> bool {
    let edges = EdgeMap::build(mesh);
    edges.is_closed() && edges.is_consistent()
}

fn solid(mesh: &EditableMesh) -> bool {
    EdgeMap::build(mesh).is_consistent() && mesh.volume() > 0.0
}

#[test]
fn part_shapes_are_closed_and_outward() {
    for shape in EVERY_SHAPE {
        let mesh = part_mesh(shape, Vec3::new(4.0, 2.0, 3.0));
        assert!(closed(&mesh), "{shape:?} is not a closed surface");
        assert!(
            mesh.volume() > 0.0,
            "{shape:?} is wound inside out (volume {})",
            mesh.volume()
        );
    }
}

#[test]
fn block_fills_requested_size() {
    let mesh = part_mesh(Shape::Block, Vec3::new(4.0, 2.0, 3.0));
    assert_eq!(mesh.face_count(), 6);
    assert_eq!(mesh.vertex_count(), 8);
    assert!((mesh.volume() - 24.0).abs() < 1.0e-3);
    let (minimum, maximum) = mesh.bounds().expect("a block has bounds");
    assert!((maximum - minimum - Vec3::new(4.0, 2.0, 3.0)).length() < 1.0e-4);
}

#[test]
fn ball_volume_approximates_sphere() {
    let mesh = part_mesh(Shape::Ball, Vec3::splat(2.0));
    let sphere = std::f32::consts::PI * 4.0 / 3.0;
    assert!(mesh.volume() > sphere * 0.95, "{}", mesh.volume());
    assert!(mesh.volume() < sphere);
}

#[test]
fn cylinder_axis_is_x() {
    let mesh = part_mesh(Shape::Cylinder, Vec3::new(4.0, 2.0, 2.0));
    let (minimum, maximum) = mesh.bounds().expect("a cylinder has bounds");
    assert!((maximum.x - 2.0).abs() < 1.0e-4 && (minimum.x + 2.0).abs() < 1.0e-4);
    let cylinder = std::f32::consts::PI * 4.0;
    assert!(mesh.volume() > cylinder * 0.95, "{}", mesh.volume());
}

#[test]
fn difference_volume_is_correct() {
    let wall = part_mesh(Shape::Block, Vec3::new(4.0, 4.0, 1.0));
    let mut cutter = part_mesh(Shape::Block, Vec3::new(1.0, 1.0, 4.0));
    cutter.translate(Vec3::ZERO);
    let cut = boolean(&wall, &cutter, BooleanOp::Difference, None);
    assert!(solid(&cut), "a difference has to stay a solid");
    assert!(
        (cut.volume() - (16.0 - 1.0)).abs() < 0.05,
        "{}",
        cut.volume()
    );
}

#[test]
fn union_volume() {
    let first = part_mesh(Shape::Block, Vec3::splat(2.0));
    let mut second = part_mesh(Shape::Block, Vec3::splat(2.0));
    second.translate(Vec3::new(1.0, 0.0, 0.0));
    let joined = boolean(&first, &second, BooleanOp::Union, None);
    assert!(solid(&joined));
    assert!((joined.volume() - 12.0).abs() < 0.05, "{}", joined.volume());
}

#[test]
fn intersection_volume_is_overlap() {
    let first = part_mesh(Shape::Block, Vec3::splat(2.0));
    let mut second = part_mesh(Shape::Block, Vec3::splat(2.0));
    second.translate(Vec3::new(1.0, 0.0, 0.0));
    let shared = boolean(&first, &second, BooleanOp::Intersection, None);
    assert!(solid(&shared));
    assert!((shared.volume() - 4.0).abs() < 0.05, "{}", shared.volume());
}

#[test]
fn cut_face_material_slot() {
    let wall = part_mesh(Shape::Block, Vec3::new(4.0, 4.0, 1.0));
    let cutter = part_mesh(Shape::Block, Vec3::new(1.0, 1.0, 4.0));
    let cut = boolean(&wall, &cutter, BooleanOp::Difference, Some(1));
    assert_eq!(cut.material_slots(), 2);
    assert_eq!(cut.bake().sections.len(), 2);
}

#[test]
fn extrude_preserves_closure_and_face_id() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let top = mesh.faces_facing(Vec3::Y, 1.0);
    assert_eq!(top.len(), 1);
    let lifted = mesh.extrude_faces(&top, 2.0);
    assert_eq!(lifted, top, "an extrude moves the face it was given");
    assert!(closed(&mesh));
    assert!((mesh.volume() - 16.0).abs() < 1.0e-3, "{}", mesh.volume());
    assert!(
        (mesh.face_centroid(top[0]).y - 3.0).abs() < 1.0e-3,
        "the face should have moved to the new top"
    );
}

#[test]
fn inset_then_extrude_makes_boss() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(4.0));
    let top = mesh.faces_facing(Vec3::Y, 1.0);
    let inner = mesh.inset_faces(&top, 1.0);
    assert_eq!(inner, top);
    mesh.extrude_faces(&inner, 1.0);
    assert!(closed(&mesh));
    assert!(
        (mesh.volume() - (64.0 + 4.0)).abs() < 1.0e-2,
        "{}",
        mesh.volume()
    );
}

#[test]
fn bevel_all_edges_preserves_solid() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let sharp = mesh.sharp_edges(20.0);
    assert_eq!(sharp.len(), 12);
    mesh.bevel_edges(&sharp, 0.2, 3);
    assert!(solid(&mesh), "a bevelled cube is still a solid");
    assert!(mesh.volume() < 8.0, "a bevel can only remove material");
    assert!(mesh.volume() > 7.5, "{}", mesh.volume());
}

#[test]
fn split_edge_updates_adjacent_faces() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let edge = mesh.edges()[0];
    let faces = mesh.edge_faces(edge);
    assert_eq!(faces.len(), 2);
    let before: Vec<usize> = faces.iter().map(|face| mesh.faces[*face].len()).collect();
    let added = mesh.split_edge(edge, 0.5).expect("the edge is there");
    for (face, was) in faces.iter().zip(before) {
        assert_eq!(mesh.faces[*face].len(), was + 1);
    }
    let middle = (mesh.positions[edge.0 as usize] + mesh.positions[edge.1 as usize]) * 0.5;
    assert!((mesh.positions[added as usize] - middle).length() < 1.0e-4);
    assert!(closed(&mesh));
}

#[test]
fn cut_face_preserves_id() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let top = mesh.faces_facing(Vec3::Y, 1.0)[0];
    let corners = mesh.faces[top].vertices().collect::<Vec<_>>();
    let other = mesh
        .cut_face(top, corners[0], corners[2])
        .expect("a diagonal");
    assert_eq!(mesh.faces[top].len(), 3);
    assert_eq!(mesh.faces[other].len(), 3);
    assert_eq!(mesh.face_count(), 7);
    assert!(closed(&mesh));
    assert_eq!(
        mesh.cut_face(top, corners[0], corners[1]),
        None,
        "adjacent corners cut nothing"
    );
}

#[test]
fn merge_vertices_uses_lowest_id() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let top = mesh.faces_facing(Vec3::Y, 1.0)[0];
    let corners: Vec<u32> = mesh.faces[top].vertices().collect();
    let survivor = mesh.merge_vertices(&corners[..2]).expect("two vertices");
    assert_eq!(survivor, corners[0].min(corners[1]));
    assert_eq!(mesh.faces[top].len(), 3, "the quad lost a corner");
    assert_eq!(mesh.face_count(), 6);
}

#[test]
fn remove_face_preserves_ids() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let last = mesh.face_slots() - 1;
    let centroid = mesh.face_centroid(last);
    assert!(mesh.remove_face(0));
    assert!(!mesh.is_face(0));
    assert_eq!(mesh.face_count(), 5);
    assert_eq!(
        mesh.face_slots(),
        6,
        "the slot stays, so ids after it still work"
    );
    assert!((mesh.face_centroid(last) - centroid).length() < 1.0e-6);
    assert_eq!(
        mesh.bake().triangle_count(),
        10,
        "a bake skips the tombstone"
    );
}

#[test]
fn compact_renumbers() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    mesh.remove_face(0);
    mesh.compact();
    assert_eq!(mesh.face_slots(), 5);
    assert_eq!(mesh.vertex_slots(), 8);
}

#[test]
fn compact_and_encoding_keep_vertex_slots() {
    let mut mesh = EditableMesh::new();
    let ids: Vec<u32> = (0..6)
        .map(|index| mesh.add_vertex(Vec3::new((index % 3) as f32, (index / 3) as f32, 0.0)))
        .collect();
    mesh.add_face(&[ids[0], ids[1], ids[4], ids[3]]);
    mesh.add_face(&[ids[1], ids[2], ids[5], ids[4]]);
    let orphan = mesh.add_vertex(Vec3::splat(9.0));
    let last = mesh.add_vertex(Vec3::new(2.0, 2.0, 0.0));
    mesh.add_face(&[ids[4], ids[5], last]);
    let read = crate::decode_mesh(&crate::encode_mesh(&mesh)).expect("what we just wrote");
    let mut expected = mesh.positions.clone();
    expected.remove(orphan as usize);
    assert_eq!(
        read.positions, expected,
        "survivors keep their order; the orphan goes"
    );
}

#[test]
fn faces_facing_matches_direction() {
    let mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    for direction in [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ] {
        assert_eq!(mesh.faces_facing(direction, 1.0).len(), 1);
    }
    assert_eq!(
        mesh.faces_facing(Vec3::Y, 91.0).len(),
        5,
        "everything but the bottom"
    );
}

#[test]
fn mesh_key_changes_with_geometry() {
    let mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let same = part_mesh(Shape::Block, Vec3::splat(2.0));
    let mut moved = mesh.clone();
    moved.translate(Vec3::new(0.0, 1.0, 0.0));
    assert_eq!(crate::mesh_key(&mesh), crate::mesh_key(&same));
    assert_ne!(crate::mesh_key(&mesh), crate::mesh_key(&moved));
}

#[test]
fn slice_halves_open() {
    let mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let (front, back) = crate::slice(&mesh, Vec3::ZERO, Vec3::Y);
    assert!(front.volume() > 0.0 && back.volume() > 0.0);
    assert!(!EdgeMap::build(&front).is_closed());
}

#[test]
fn fill_holes_after_slice_produces_solids() {
    let mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let (mut front, mut back) = crate::slice(&mesh, Vec3::ZERO, Vec3::Y);
    assert_eq!(front.fill_holes(0), 1);
    assert_eq!(back.fill_holes(0), 1);
    assert!(closed(&front) && closed(&back));
    assert!((front.volume() - 4.0).abs() < 1.0e-2, "{}", front.volume());
    assert!((back.volume() - 4.0).abs() < 1.0e-2, "{}", back.volume());
}

#[test]
fn chamfer_removes_expected_volume() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let edge = mesh.sharp_edges(20.0)[0];
    mesh.bevel_edges(&[edge], 0.25, 1);
    let removed = 0.25 * 0.25 * 0.5 * 2.0;
    assert!(
        (mesh.volume() - (8.0 - removed)).abs() < 1.0e-3,
        "{}",
        mesh.volume()
    );
}

#[test]
fn corner_normals_survive_serialization_append_and_transform() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    let normal = Vec3::new(1.0, 2.0, 3.0).normalize();
    for face in &mut mesh.faces {
        for corner in &mut face.corners {
            corner.normal = Some(normal);
        }
    }
    let bytes = crate::encode_mesh(&mesh);
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        3,
        "written packed"
    );
    let restored = crate::decode_mesh(&bytes).unwrap();
    assert_eq!(restored, mesh);
    let mut appended = crate::EditableMesh::new();
    appended.append(&restored);
    assert_eq!(appended.faces[0].corners[0].normal, Some(normal));
    appended.scale(Vec3::new(-2.0, 1.0, 0.5));
    let expected = (normal / Vec3::new(-2.0, 1.0, 0.5)).normalize();
    assert!((appended.faces[0].corners[0].normal.unwrap() - expected).length() < 1e-6);
    assert!((Vec3::from_array(appended.bake().vertices[0].normal) - expected).length() < 1e-6);
    assert!(crate::decode_mesh(&bytes[..bytes.len() - 1]).is_none());
    let old = super::baked::encode_mesh_plain(&part_mesh(Shape::Block, Vec3::ONE));
    assert_eq!(u16::from_le_bytes([old[6], old[7]]), 1);
    assert!(crate::decode_mesh(&old).is_some());
}

fn imported_like(side: u32) -> EditableMesh {
    let mut mesh = EditableMesh::new();
    let at = |x: u32, z: u32| {
        let (u, v) = (x as f32 / side as f32, z as f32 / side as f32);
        (
            Vec3::new(u * 10.0, (u * 7.0).sin() * (v * 5.0).cos(), v * 10.0),
            Vec2::new(u, v),
            Vec3::new(-(u * 7.0).cos() * 0.3, 1.0, (v * 5.0).sin() * 0.2).normalize(),
        )
    };
    for z in 0..=side {
        for x in 0..=side {
            mesh.add_vertex(at(x, z).0);
        }
    }
    let index = |x: u32, z: u32| z * (side + 1) + x;
    for z in 0..side {
        for x in 0..side {
            for triangle in [
                [(x, z), (x, z + 1), (x + 1, z)],
                [(x + 1, z), (x, z + 1), (x + 1, z + 1)],
            ] {
                let corners = triangle
                    .iter()
                    .map(|&(cx, cz)| {
                        let (_, uv, normal) = at(cx, cz);
                        crate::mesh::Corner {
                            vertex: index(cx, cz),
                            uv,
                            normal: Some(normal),
                            uv2: None,
                            seam: false,
                            color: None,
                        }
                    })
                    .collect();
                mesh.push_face(crate::mesh::Face {
                    corners,
                    material: u16::from(x >= side / 2),
                    smooth: true,
                });
            }
        }
    }
    mesh
}

#[test]
fn packed_encoding_is_exact() {
    let mut mixed = part_mesh(Shape::Cylinder, Vec3::new(4.0, 2.0, 2.0));
    mixed.set_face_uvs(0, &[Vec2::new(0.25, -0.0); 4]);
    let mut expected = mixed.clone();
    expected.faces.remove(1);
    mixed.remove_face(1);
    let mut imported = imported_like(24);
    imported.compact();
    imported.faces[3].corners[1].normal = None;
    imported.faces[7].material = 900;
    imported.smooth_angle = 47.5;
    let empty = EditableMesh::new();
    for (source, expected) in [
        (&mixed, &expected),
        (&imported, &imported),
        (&empty, &empty),
    ] {
        let read = crate::decode_mesh(&crate::encode_mesh(source)).expect("what we just wrote");
        assert_eq!(
            &read, expected,
            "every surviving value comes back bit for bit"
        );
    }
}

#[test]
fn vertex_colours_survive_packing_at_eight_bits() {
    let mut mesh = part_mesh(Shape::Block, Vec3::splat(2.0));
    mesh.faces[2].corners[1].color = Some([1.0, 0.5, 0.0, 0.25]);
    let read = crate::decode_mesh(&crate::encode_mesh(&mesh)).expect("what we just wrote");
    let colour = read.faces[2].corners[1].color.expect("kept");
    let expected = [1.0, 128.0 / 255.0, 0.0, 64.0 / 255.0];
    assert!(
        colour
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-6),
        "{colour:?}"
    );
    assert_eq!(
        read.faces[0].corners[0].color,
        Some([1.0; 4]),
        "corners without one read white"
    );
}

#[test]
fn reader_accepts_uncompressed_meshes() {
    let mut mesh = imported_like(6);
    mesh.compact();
    let plain = super::baked::encode_mesh_plain(&mesh);
    assert_eq!(crate::decode_mesh(&plain).expect("plain"), mesh);
    let mut bare = part_mesh(Shape::Block, Vec3::splat(2.0));
    bare.compact();
    let version_one = super::baked::encode_mesh_plain(&bare);
    assert_eq!(u16::from_le_bytes([version_one[6], version_one[7]]), 1);
    assert_eq!(crate::decode_mesh(&version_one).expect("version 1"), bare);
}

#[test]
fn packed_encoding_reduces_mesh_size() {
    let mesh = imported_like(200);
    let plain = super::baked::encode_mesh_plain(&mesh).len();
    let packed = crate::encode_mesh(&mesh).len();
    let triangles = mesh.face_count();
    assert!(
        packed * 3 < plain,
        "{triangles} triangles: packed {packed} bytes ({:.1}/triangle) vs plain {plain} ({:.1}/triangle)",
        packed as f64 / triangles as f64,
        plain as f64 / triangles as f64,
    );
}

#[test]
fn decoder_rejects_corrupt_packed_meshes() {
    assert!(crate::decode_mesh(b"not a mesh at all").is_none());
    assert!(crate::decode_mesh(&[]).is_none());
    let bytes = crate::encode_mesh(&imported_like(8));
    for cut in [8, 12, 20, 30, bytes.len() / 2, bytes.len() - 1] {
        assert!(crate::decode_mesh(&bytes[..cut]).is_none(), "cut at {cut}");
    }
    for field in 0..4 {
        let mut lying = bytes.clone();
        let at = 12 + field * 4;
        lying[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(crate::decode_mesh(&lying).is_none(), "count {field}");
    }
    for at in 8..bytes.len() {
        let mut flipped = bytes.clone();
        flipped[at] ^= 0x5a;
        let _ = crate::decode_mesh(&flipped);
    }
}
