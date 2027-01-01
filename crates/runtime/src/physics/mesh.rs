use glam::Vec3;
use parry3d::math::{Point, Vector};
use parry3d::shape::{SharedShape, TriMesh, TriMeshFlags};

use crate::instance::GeometryComponent;
use crate::instance::object::{
    ColliderShape, ColliderSource, Fidelity, GeometrySource, ObjectComponent, Shape,
};

#[derive(Default)]
pub(crate) struct GeometryColliders(std::sync::Mutex<Vec<GeometryColliderSlot>>);

struct GeometryColliderSlot {
    scale: [u32; 3],
    anchored: bool,
    shape: Option<SharedShape>,
}

const GEOMETRY_COLLIDER_SLOTS: usize = 8;

const ALLOWED_LINEAR_ERROR: f32 = 0.001;

impl PartialEq for GeometryColliders {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for GeometryColliders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GeometryColliders(..)")
    }
}

impl GeometryColliders {
    fn get_or_build(
        &self,
        scale: Vec3,
        anchored: bool,
        build: impl FnOnce() -> Option<SharedShape>,
    ) -> Option<SharedShape> {
        let key = scale.to_array().map(f32::to_bits);
        let mut slots = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = slots
            .iter()
            .find(|slot| slot.scale == key && slot.anchored == anchored)
        {
            return slot.shape.clone();
        }
        let shape = build();
        if slots.len() >= GEOMETRY_COLLIDER_SLOTS {
            slots.remove(0);
        }
        slots.push(GeometryColliderSlot {
            scale: key,
            anchored,
            shape: shape.clone(),
        });
        shape
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedShape {
    pub shape: Shape,
    pub size: Vec3,
    pub exact: Option<SharedShape>,
}

impl PartialEq for ResolvedShape {
    fn eq(&self, other: &Self) -> bool {
        self.shape == other.shape
            && self.size == other.size
            && match (&self.exact, &other.exact) {
                (None, None) => true,
                (Some(a), Some(b)) => same_exact(a, b),
                _ => false,
            }
    }
}

pub fn exact_key(exact: &SharedShape) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    if let Some(cylinder) = exact.as_cylinder() {
        (
            1u8,
            cylinder.half_height.to_bits(),
            cylinder.radius.to_bits(),
        )
            .hash(&mut hasher);
    } else if let Some(capsule) = exact.as_capsule() {
        (
            2u8,
            capsule.half_height().to_bits(),
            capsule.radius.to_bits(),
        )
            .hash(&mut hasher);
    } else {
        (3u8, std::sync::Arc::as_ptr(&exact.0) as *const () as usize).hash(&mut hasher);
    }
    hasher.finish()
}

pub fn same_exact(a: &SharedShape, b: &SharedShape) -> bool {
    if std::sync::Arc::ptr_eq(&a.0, &b.0) {
        return true;
    }
    match (
        a.as_cylinder(),
        b.as_cylinder(),
        a.as_capsule(),
        b.as_capsule(),
    ) {
        (Some(a), Some(b), ..) => a.half_height == b.half_height && a.radius == b.radius,
        (_, _, Some(a), Some(b)) => a.segment == b.segment && a.radius == b.radius,
        _ => false,
    }
}

fn bounded(size: Vec3) -> Vec3 {
    size.abs().max(Vec3::splat(0.0003))
}

pub fn collider_shape(object: &ObjectComponent, dynamic: bool) -> Option<ResolvedShape> {
    let collider = object.collider.as_ref()?;
    let posed = object.collision_scale;
    Some(match collider.source {
        ColliderSource::Primitive { shape, size } => {
            let size = bounded(size * posed);
            match shape {
                ColliderShape::Box => ResolvedShape {
                    shape: Shape::Block,
                    size,
                    exact: None,
                },
                ColliderShape::Ball => ResolvedShape {
                    shape: Shape::Ball,
                    size,
                    exact: None,
                },
                ColliderShape::Wedge => ResolvedShape {
                    shape: Shape::Wedge,
                    size,
                    exact: None,
                },
                ColliderShape::Cylinder => ResolvedShape {
                    shape: Shape::Block,
                    size,
                    exact: Some(SharedShape::cylinder(
                        size.y * 0.5,
                        size.x.min(size.z) * 0.5,
                    )),
                },
                ColliderShape::Capsule => {
                    let radius = size.x.min(size.z) * 0.5;
                    ResolvedShape {
                        shape: Shape::Block,
                        size,
                        exact: Some(SharedShape::capsule_y(
                            (size.y * 0.5 - radius).max(0.0),
                            radius,
                        )),
                    }
                }
            }
        }
        ColliderSource::FromGeometry { fidelity } => {
            let geometry = object.geometry.as_ref()?;
            let scaled = geometry.size * posed;
            let size = bounded(scaled);
            match (&geometry.source, fidelity) {
                (_, Fidelity::Box) | (GeometrySource::Asset(_), _) => ResolvedShape {
                    shape: Shape::Block,
                    size,
                    exact: None,
                },
                (GeometrySource::Primitive(Shape::Truss), _) => ResolvedShape {
                    shape: Shape::Block,
                    size,
                    exact: None,
                },
                (GeometrySource::Primitive(shape), _) => ResolvedShape {
                    shape: *shape,
                    size,
                    exact: None,
                },
                (GeometrySource::Mesh(mesh), Fidelity::Hull) => ResolvedShape {
                    shape: Shape::Block,
                    size,
                    exact: mesh_collider(mesh, scaled, false),
                },
                (GeometrySource::Mesh(mesh), Fidelity::Exact) => ResolvedShape {
                    shape: Shape::Block,
                    size,
                    exact: mesh_collider(mesh, scaled, !dynamic),
                },
            }
        }
    })
}

pub fn mesh_collider(mesh: &GeometryComponent, size: Vec3, surface: bool) -> Option<SharedShape> {
    let (baked, colliders, scale) = mesh.collision_source(size);
    if baked.is_empty() {
        return None;
    }
    colliders.get_or_build(scale, surface, || {
        build_geometry_collider(baked, scale, surface)
    })
}

pub(crate) fn trimesh(
    vertices: Vec<Point<f32>>,
    indices: Vec<[u32; 3]>,
    flags: TriMeshFlags,
) -> Option<SharedShape> {
    let grown = TriMesh::with_flags(vertices, indices, flags).ok()?;
    Some(SharedShape::new(grown.clone()))
}

fn build_geometry_collider(
    baked: &asterune_geometry::BakedGeometry,
    scale: Vec3,
    anchored: bool,
) -> Option<SharedShape> {
    let point = |position: [f32; 3]| {
        Point::new(
            position[0] * scale.x,
            position[1] * scale.y,
            position[2] * scale.z,
        )
    };
    if anchored {
        let vertices: Vec<Point<f32>> = baked
            .vertices
            .iter()
            .map(|vertex| point(vertex.position))
            .collect();
        let indices: Vec<[u32; 3]> = baked
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| [triangle[0], triangle[1], triangle[2]])
            .collect();
        if let Some(shape) = convex_surface_shape(&vertices, &indices) {
            return Some(shape);
        }
        return trimesh(
            vertices.clone(),
            indices.clone(),
            TriMeshFlags::ORIENTED | TriMeshFlags::MERGE_DUPLICATE_VERTICES,
        )
        .or_else(|| trimesh(vertices, indices, TriMeshFlags::empty()));
    }
    let hull: Vec<Point<f32>> = baked
        .hull
        .iter()
        .map(|position| point(position.to_array()))
        .collect();
    (hull.len() >= 4)
        .then(|| SharedShape::convex_hull(&hull))
        .flatten()
}

fn convex_surface_shape(vertices: &[Point<f32>], triangles: &[[u32; 3]]) -> Option<SharedShape> {
    use std::collections::HashMap;

    const MAX_VERTICES: usize = 4096;
    const MAX_PLANE_TESTS: usize = 2_000_000;
    if vertices.len() > MAX_VERTICES
        || triangles.len() < 4
        || triangles.len().saturating_mul(vertices.len()) > MAX_PLANE_TESTS
    {
        return None;
    }
    let mut unique = Vec::new();
    let mut positions = HashMap::new();
    let mut remap = Vec::with_capacity(vertices.len());
    for point in vertices {
        if !point.coords.iter().all(|value| value.is_finite()) {
            return None;
        }
        let key = [point.x, point.y, point.z].map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        let id = *positions.entry(key).or_insert_with(|| {
            let id = unique.len() as u32;
            unique.push(*point);
            id
        });
        remap.push(id);
    }
    if unique.len() < 4 {
        return None;
    }
    let center = unique.iter().map(|v| v.coords).sum::<Vector<f32>>() / unique.len() as f32;
    let extent = unique
        .iter()
        .map(|v| (v.coords - center).norm())
        .fold(0.0_f32, f32::max);
    let tolerance = ALLOWED_LINEAR_ERROR.min(extent * 1.0e-3);
    let mut edges: HashMap<(u32, u32), (u32, i32)> = HashMap::new();
    for triangle in triangles {
        let ids = [
            *remap.get(triangle[0] as usize)?,
            *remap.get(triangle[1] as usize)?,
            *remap.get(triangle[2] as usize)?,
        ];
        let [a, b, c] = ids.map(|id| unique[id as usize]);
        let normal = (b - a).cross(&(c - a)).try_normalize(1.0e-12)?;
        if unique
            .iter()
            .any(|point| (point - a).dot(&normal) > tolerance)
        {
            return None;
        }
        for (from, to) in [(ids[0], ids[1]), (ids[1], ids[2]), (ids[2], ids[0])] {
            let edge = edges.entry((from.min(to), from.max(to))).or_default();
            edge.0 += 1;
            edge.1 += if from < to { 1 } else { -1 };
            if edge.0 > 2 {
                return None;
            }
        }
    }
    if edges.values().any(|edge| *edge != (2, 0)) {
        return None;
    }
    SharedShape::convex_hull(&unique)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parry3d::math::Isometry;

    fn cube() -> (Vec<Point<f32>>, Vec<[u32; 3]>) {
        let shape = SharedShape::cuboid(1.0, 1.0, 1.0);
        shape.as_cuboid().unwrap().to_trimesh()
    }

    #[test]
    fn convex_surface_welds_seams() {
        let (vertices, indices) = cube();
        let split: Vec<_> = indices
            .iter()
            .flatten()
            .map(|id| vertices[*id as usize])
            .collect();
        let triangles: Vec<_> = (0..split.len() as u32)
            .step_by(3)
            .map(|i| [i, i + 1, i + 2])
            .collect();
        let shape = convex_surface_shape(&split, &triangles).expect("closed convex cube");
        assert!(shape.as_convex_polyhedron().is_some());
        assert_eq!(
            shape.compute_local_aabb(),
            SharedShape::cuboid(1.0, 1.0, 1.0).compute_local_aabb()
        );
    }

    #[test]
    fn non_convex_surfaces_use_triangle_mesh() {
        let (vertices, indices) = cube();
        assert!(
            convex_surface_shape(&vertices, &indices[1..]).is_none(),
            "open face"
        );
        let mut dented = vertices.clone();
        dented[0] = Point::origin();
        assert!(
            convex_surface_shape(&dented, &indices).is_none(),
            "concave dent"
        );
        let mut reversed = indices.clone();
        reversed[0].swap(0, 1);
        assert!(
            convex_surface_shape(&vertices, &reversed).is_none(),
            "inconsistent winding"
        );
        let mut duplicate = indices.clone();
        duplicate.push(indices[0]);
        assert!(
            convex_surface_shape(&vertices, &duplicate).is_none(),
            "non-manifold"
        );
        let flat: Vec<_> = vertices.iter().map(|v| Point::new(v.x, 0.0, v.z)).collect();
        assert!(
            convex_surface_shape(&flat, &indices).is_none(),
            "zero volume"
        );
        let mut invalid = vertices.clone();
        invalid[0].x = f32::NAN;
        assert!(convex_surface_shape(&invalid, &indices).is_none());
        let mut invalid = indices.clone();
        invalid[0][0] = u32::MAX;
        assert!(convex_surface_shape(&vertices, &invalid).is_none());
    }

    #[test]
    fn tessellation_dents_bounded() {
        for scale in [1.0, 0.01] {
            let (mut vertices, mut indices) = cube();
            for vertex in &mut vertices {
                vertex.coords *= scale;
            }
            let [a, b, c] = indices.pop().unwrap();
            let normal = (vertices[b as usize] - vertices[a as usize])
                .cross(&(vertices[c as usize] - vertices[a as usize]))
                .normalize();
            let center = (vertices[a as usize].coords
                + vertices[b as usize].coords
                + vertices[c as usize].coords)
                / 3.0;
            let tip = vertices.len() as u32;
            vertices.push(Point::from(center - normal * (0.0001 * scale)));
            indices.extend([[a, b, tip], [b, c, tip], [c, a, tip]]);
            assert!(
                convex_surface_shape(&vertices, &indices).is_some(),
                "a closed tessellation dent within contact tolerance is recognized"
            );
            vertices[tip as usize] = Point::from(center - normal * (0.01 * scale));
            assert!(
                convex_surface_shape(&vertices, &indices).is_none(),
                "a larger cavity stays a triangle mesh even on a small part"
            );
        }
    }

    #[test]
    fn convex_part_single_manifold() {
        use parry3d::query::{DefaultQueryDispatcher, PersistentQueryDispatcher, Ray};
        let (vertices, indices) = cube();
        let mut faces: Vec<_> = indices
            .iter()
            .map(|t| t.map(|i| vertices[i as usize]))
            .collect();
        for _ in 0..2 {
            faces = faces
                .into_iter()
                .flat_map(|[a, b, c]| {
                    let ab = Point::from((a.coords + b.coords) * 0.5);
                    let bc = Point::from((b.coords + c.coords) * 0.5);
                    let ca = Point::from((c.coords + a.coords) * 0.5);
                    [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
                })
                .collect();
        }
        let vertices: Vec<_> = faces.into_iter().flatten().collect();
        let indices: Vec<_> = (0..vertices.len() as u32)
            .step_by(3)
            .map(|i| [i, i + 1, i + 2])
            .collect();
        let mut mesh = crate::instance::geometry::EditableMesh::new();
        for vertex in &vertices {
            mesh.add_vertex(Vec3::new(vertex.x, vertex.y, vertex.z));
        }
        for triangle in &indices {
            mesh.push_face(crate::instance::geometry::MeshFace::new(
                triangle
                    .iter()
                    .map(|id| asterune_geometry::Corner::new(*id, glam::Vec2::ZERO))
                    .collect(),
            ));
        }
        let mesh = crate::instance::geometry::GeometryComponent::from_mesh(mesh);
        let optimized =
            mesh_collider(&mesh, Vec3::new(4.0, 2.0, 6.0), false).expect("valid baked mesh");
        assert!(optimized.as_convex_polyhedron().is_some());
        let scaled: Vec<_> = vertices
            .iter()
            .map(|p| Point::new(p.x * 2.0, p.y, p.z * 3.0))
            .collect();
        let original = SharedShape::trimesh(scaled, indices).unwrap();
        let other = SharedShape::cuboid(3.0, 0.5, 4.0);
        let count = |shape: &SharedShape| {
            let mut manifolds: Vec<parry3d::query::ContactManifold<(), ()>> = Vec::new();
            DefaultQueryDispatcher
                .contact_manifolds(
                    &Isometry::translation(0.0, 1.4, 0.0),
                    shape.as_ref(),
                    other.as_ref(),
                    0.002,
                    &mut manifolds,
                    &mut None,
                )
                .unwrap();
            manifolds.iter().filter(|m| !m.points.is_empty()).count()
        };
        assert!(
            count(&original) > 20,
            "fixture must exercise triangle contact amplification"
        );
        assert_eq!(count(&optimized), 1);
        for axis in [Vector::x(), Vector::y(), Vector::z()] {
            for offset in [-0.3, 0.0, 0.4] {
                let ray = Ray::new(
                    Point::from(axis * 10.0 + Vector::new(offset, offset, offset)),
                    -axis,
                );
                let expected = original
                    .cast_local_ray_and_get_normal(&ray, 20.0, false)
                    .unwrap();
                let actual = optimized
                    .cast_local_ray_and_get_normal(&ray, 20.0, false)
                    .unwrap();
                assert!((actual.time_of_impact - expected.time_of_impact).abs() < 1.0e-4);
                assert!(actual.normal.dot(&expected.normal) > 0.999);
            }
        }
    }
}
