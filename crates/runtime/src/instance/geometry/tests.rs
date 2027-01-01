use glam::{Quat, Vec3};

use super::*;
use crate::instance::InstanceComponent;
use crate::instance::object::{GeometrySource, ObjectComponent, Pose, Renderable};
use crate::place;

fn shaped(shape: Shape, position: Vec3, size: Vec3) -> (Geometry, Pose) {
    (Geometry::primitive(shape, size), Pose::at(position))
}

fn meshed(size: Vec3) -> Geometry {
    Geometry {
        stamp: 0,
        size,
        source: GeometrySource::Mesh(Box::new(GeometryComponent::from_shape(Shape::Block, size))),
    }
}

fn some_operand() -> OperandRecord {
    let object = ObjectComponent {
        geometry: Some(Geometry::primitive(Shape::Block, Vec3::splat(2.0))),
        ..ObjectComponent::default()
    };
    record_operand(&object, Pose::IDENTITY, Pose::IDENTITY, "Wall")
}

#[test]
fn new_mesh_geometry_is_block() {
    let geometry = meshed(Vec3::new(4.0, 2.0, 3.0));
    let held = geometry.source.mesh().expect("a mesh of its own");
    assert_eq!(held.mesh().face_count(), 6);
    assert_eq!(held.triangle_count(), 12);
    assert!((held.extent() - Vec3::new(4.0, 2.0, 3.0)).length() < 1.0e-3);
    assert!((held.scale_for(geometry.size) - Vec3::ONE).length() < 1.0e-4);
}

#[test]
fn resize_scales_mesh() {
    let mut geometry = meshed(Vec3::splat(2.0));
    geometry.size = Vec3::new(4.0, 2.0, 2.0);
    let scale = geometry
        .source
        .mesh()
        .expect("mesh")
        .scale_for(geometry.size);
    assert!((scale - Vec3::new(2.0, 1.0, 1.0)).length() < 1.0e-4);
    let mesh = mesh_of(&geometry);
    let (minimum, maximum) = mesh.bounds().expect("bounds");
    assert!((maximum - minimum - Vec3::new(4.0, 2.0, 2.0)).length() < 1.0e-3);
}

#[test]
fn primitive_geometry_is_valid_operand() {
    let mesh = mesh_of(&Geometry::primitive(Shape::Ball, Vec3::splat(2.0)));
    assert!(!mesh.is_empty());
    assert!(
        mesh.volume() > 3.9 && mesh.volume() < 4.2,
        "{}",
        mesh.volume()
    );
}

#[test]
fn operand_transformed_to_subject_space() {
    let subject = Pose::new(
        Vec3::new(10.0, 0.0, 0.0),
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
    );
    let (cutter, cutter_at) = shaped(Shape::Block, Vec3::new(12.0, 0.0, 0.0), Vec3::splat(1.0));
    let mesh = operand_mesh(subject, &cutter, cutter_at);
    let centre = mesh
        .bounds()
        .map(|(min, max)| (min + max) * 0.5)
        .expect("bounds");
    assert!(
        (centre - Vec3::new(0.0, 0.0, 2.0)).length() < 1.0e-3,
        "{centre}"
    );
}

#[test]
fn subtraction_preserves_subject_position() {
    let (wall, wall_at) = shaped(
        Shape::Block,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(8.0, 6.0, 1.0),
    );
    let (cutter, cutter_at) = shaped(
        Shape::Block,
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::new(3.0, 4.0, 2.0),
    );
    let combined = combine(
        (&wall, wall_at),
        &[(&cutter, cutter_at)],
        BooleanOp::Difference,
        None,
    )
    .expect("a doorway");
    assert!(combined.mesh.volume() > 0.0);
    assert!((combined.size - Vec3::new(8.0, 6.0, 1.0)).length() < 1.0e-2);
    assert!(combined.offset.length() < 1.0e-3, "{}", combined.offset);
}

#[test]
fn empty_subtraction_returns_error() {
    let (subject, subject_at) = shaped(Shape::Block, Vec3::ZERO, Vec3::splat(2.0));
    let (cutter, cutter_at) = shaped(Shape::Block, Vec3::ZERO, Vec3::splat(6.0));
    let error = combine(
        (&subject, subject_at),
        &[(&cutter, cutter_at)],
        BooleanOp::Difference,
        None,
    )
    .expect_err("nothing is left");
    assert_eq!(error, GeometryError::Empty);
    assert!(error.to_string().contains("empty"));
}

#[test]
fn union_result_centred() {
    let (first, first_at) = shaped(Shape::Block, Vec3::ZERO, Vec3::splat(2.0));
    let (second, second_at) = shaped(Shape::Block, Vec3::new(4.0, 0.0, 0.0), Vec3::splat(2.0));
    let combined = combine(
        (&first, first_at),
        &[(&second, second_at)],
        BooleanOp::Union,
        None,
    )
    .expect("two blocks with a gap still union");
    assert!((combined.offset - Vec3::new(2.0, 0.0, 0.0)).length() < 1.0e-3);
    assert!((combined.size - Vec3::new(6.0, 2.0, 2.0)).length() < 1.0e-2);
    let centre = combined
        .mesh
        .bounds()
        .map(|(min, max)| (min + max) * 0.5)
        .expect("bounds");
    assert!(
        centre.length() < 1.0e-3,
        "the mesh is centred on the Object"
    );
}

#[test]
fn mesh_edit_rebuilds_triangles_and_hull() {
    let mut component = GeometryComponent::from_shape(Shape::Block, Vec3::splat(2.0));
    let before = component.baked().key;
    let hull_before = component.baked().hull.len();
    component.edit(|mesh| {
        let top = mesh.faces_facing(Vec3::Y, 1.0);
        mesh.extrude_faces(&top, 2.0);
    });
    assert_ne!(
        component.baked().key,
        before,
        "the mesh changed, so its key did"
    );
    assert_eq!(
        component.triangle_count(),
        component.mesh().triangle_count()
    );
    assert!(hull_before >= 4 && component.baked().hull.len() >= 4);
    assert!((component.extent() - Vec3::new(2.0, 4.0, 2.0)).length() < 1.0e-3);
}

#[test]
fn edited_mesh_blocks_separate() {
    let mut component = GeometryComponent::from_shape(Shape::Block, Vec3::splat(2.0));
    component.operands = vec![some_operand()];
    assert!(component.can_separate());
    component.edit(|mesh| mesh.smooth_angle = 45.0);
    assert!(
        !component.can_separate(),
        "an edited mesh is not the union of anything any more"
    );
}

#[test]
fn mesh_and_operands_round_trip() {
    let mut component = GeometryComponent::from_shape(Shape::Wedge, Vec3::new(4.0, 2.0, 3.0));
    component.operands = vec![some_operand()];
    let record = component.to_record();
    let read = GeometryComponent::from_record(&record);
    assert_eq!(read.mesh().face_count(), component.mesh().face_count());
    assert!((read.extent() - component.extent()).length() < 1.0e-4);
    assert_eq!(read.operands, component.operands);
    assert!(read.can_separate());
}

#[test]
fn mesh_reread_reuses_bake_and_bytes() {
    let component = GeometryComponent::from_shape(Shape::Cylinder, Vec3::new(3.0, 5.0, 3.0));
    let record = component.to_record();
    let first = GeometryComponent::from_record(&record);
    let second = GeometryComponent::from_record(&record);
    assert!(
        Arc::ptr_eq(first.baked(), second.baked()),
        "the second read is not baked again"
    );
    assert_eq!(first.mesh().face_count(), component.mesh().face_count());
    assert_eq!(second.to_record(), record, "written back as it was read");

    let mut edited = second.clone();
    edited.edit(|mesh| mesh.smooth_angle = 61.5);
    assert_ne!(
        edited.to_record().mesh,
        record.mesh,
        "an edited mesh is written as it is now, not as it was read"
    );
    drop((first, second, edited));
    let fresh = GeometryComponent::from_record(&record);
    assert_eq!(fresh.mesh().face_count(), component.mesh().face_count());
}

fn crumpled(side: u32, seed: u32) -> asterune_geometry::EditableMesh {
    use asterune_geometry::{Corner, Face};
    let mut mesh = asterune_geometry::EditableMesh::new();
    let mut state = seed | 1;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    for z in 0..=side {
        for x in 0..=side {
            mesh.positions
                .push(Vec3::new(x as f32 + random() * 0.6, random(), z as f32));
        }
    }
    for z in 0..side {
        for x in 0..side {
            let at = z * (side + 1) + x;
            let corner = |vertex: u32| Corner::new(vertex, glam::Vec2::new(random(), random()));
            mesh.faces.push(Face::new(
                [at, at + side + 1, at + side + 2, at + 1]
                    .map(corner)
                    .to_vec(),
            ));
        }
    }
    mesh
}

#[test]
fn shared_meshes_load_with_small_thread_pool() {
    const MESHES: usize = 3;
    const COPIES: usize = 64;
    let project = std::env::temp_dir().join(format!("shared-meshes-{}", std::process::id()));
    std::fs::create_dir_all(&project).unwrap();
    let bytes = {
        let mut arena = crate::instance::InstanceArena::default();
        let meshes: Vec<_> = (0..MESHES)
            .map(|index| GeometryComponent::from_mesh(crumpled(96, 7 + index as u32)))
            .collect();
        assert!(meshes[0].to_record().mesh.len() > 128 * 1024);
        for copy in 0..MESHES * COPIES {
            let source = GeometrySource::Mesh(Box::new(meshes[copy % MESHES].clone()));
            let object = ObjectComponent {
                geometry: Some(Geometry {
                    source,
                    ..Geometry::primitive(Shape::Block, Vec3::ONE)
                }),
                ..ObjectComponent::default()
            };
            arena.allocate(
                crate::instance::ClassId::Object,
                "Copy",
                InstanceComponent::Object(object),
            );
        }
        crate::serialize::save_astx(&arena).unwrap()
    };
    crate::blobs::set_project_dir(Some(project.clone()));
    let (done, loaded) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        let arena = pool.install(|| crate::serialize::load_astx(&bytes));
        let _ = done.send(arena.map(|arena| arena.iter().count()).unwrap_or(0));
    });
    let count = loaded.recv_timeout(std::time::Duration::from_secs(60));
    crate::blobs::flush_background();
    let _ = std::fs::remove_dir_all(project);
    assert_eq!(count, Ok(MESHES * COPIES));
}

#[test]
fn resized_part_extent_round_trip() {
    let mut component = GeometryComponent::from_shape(Shape::Block, Vec3::splat(2.0));
    component.operands.clear();
    let mut record = component.to_record();
    record.extent = Some([4.0, 4.0, 4.0]);
    let read = GeometryComponent::from_record(&record);
    assert!((read.extent() - Vec3::splat(4.0)).length() < 1.0e-4);
    record.extent = None;
    let read = GeometryComponent::from_record(&record);
    assert!((read.extent() - Vec3::splat(2.0)).length() < 1.0e-4);
}

#[test]
fn mesh_object_texture_round_trips() {
    let object = ObjectComponent {
        geometry: Some(meshed(Vec3::splat(2.0))),
        renderable: Some(Renderable {
            texture: Some("asset://images/earth/albedo.png".into()),
            ..Renderable::default()
        }),
        ..ObjectComponent::default()
    };
    let mut arena = crate::instance::InstanceArena::default();
    let id = arena.allocate(
        crate::instance::ClassId::Object,
        "Mesh",
        InstanceComponent::Object(object),
    );
    let record = place::record_for(arena.get(id).unwrap());
    let InstanceComponent::Object(read) = place::component_from_record(&record) else {
        panic!("an Object comes back an Object");
    };
    assert_eq!(
        read.renderable.as_ref().unwrap().texture(),
        "asset://images/earth/albedo.png",
        "the picture is saved with the mesh"
    );
    assert!(
        read.geometry.as_ref().unwrap().source.mesh().is_some(),
        "and the mesh came back with it"
    );
}

#[test]
fn undecodable_mesh_loads_empty_and_preserves_bytes() {
    let record = GeometryRecord {
        mesh: b"not a mesh".to_vec().into(),
        ..GeometryRecord::default()
    };
    let read = GeometryComponent::from_record(&record);
    assert!(read.mesh().is_empty());
    assert_eq!(read.triangle_count(), 0);
    assert!(read.is_undecodable());
    assert_eq!(
        read.to_record().mesh,
        std::sync::Arc::<[u8]>::from(&b"not a mesh"[..])
    );
    let mut edited = read.clone();
    edited.set_mesh(asterune_geometry::part_mesh(
        GeometryShape::Block,
        Vec3::ONE,
    ));
    assert!(!edited.is_undecodable());
    assert!(asterune_geometry::decode_mesh(&edited.to_record().mesh).is_some());
}

#[test]
fn mesh_with_nan_or_degenerate_face_fails_decode() {
    let mut mesh = asterune_geometry::part_mesh(GeometryShape::Block, Vec3::ONE);
    let sound = asterune_geometry::encode_mesh(&mesh);
    assert!(asterune_geometry::decode_mesh(&sound).is_some());

    mesh.positions[0].x = f32::NAN;
    assert!(asterune_geometry::decode_mesh(&asterune_geometry::encode_mesh(&mesh)).is_none());

    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"ASTMSH");
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&0.0f32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    for _ in 0..6 {
        bytes.extend_from_slice(&0.0f32.to_le_bytes());
    }
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.push(0);
    for vertex in 0..2u32 {
        bytes.extend_from_slice(&vertex.to_le_bytes());
        bytes.extend_from_slice(&0.0f32.to_le_bytes());
        bytes.extend_from_slice(&0.0f32.to_le_bytes());
    }
    assert!(asterune_geometry::decode_mesh(&bytes).is_none());
}

#[test]
fn part_shape_meshes_fill_bounds() {
    for shape in [
        Shape::Block,
        Shape::Ball,
        Shape::Cylinder,
        Shape::Wedge,
        Shape::Ramp,
        Shape::InvertedRamp,
        Shape::CornerWedge,
        Shape::Prism,
        Shape::Pyramid,
        Shape::Truss,
    ] {
        let mesh = asterune_geometry::part_mesh(shape_of(shape), Vec3::new(4.0, 2.0, 3.0));
        assert!(mesh.volume() > 0.0, "{shape:?} is inside out");
        let (minimum, maximum) = mesh.bounds().expect("bounds");
        assert!(
            (maximum - minimum - Vec3::new(4.0, 2.0, 3.0)).length() < 0.2,
            "{shape:?} does not fill the box it was asked for"
        );
    }
}
