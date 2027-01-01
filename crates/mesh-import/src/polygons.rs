use std::collections::HashMap;

use asterune_geometry::mesh::{Corner, EdgeMap, Face};
use asterune_geometry::{EPSILON, EditableMesh};
use glam::Vec3;

pub fn merge_coplanar(mesh: &mut EditableMesh, angle: f32) -> usize {
    let limit = angle.clamp(0.0, 89.0).to_radians().cos();
    let edges = EdgeMap::build(mesh);
    let normals: Vec<Vec3> = (0..mesh.faces.len())
        .map(|index| mesh.face_normal(index))
        .collect();
    let span = mesh
        .bounds()
        .map(|(min, max)| (max - min).max_element())
        .unwrap_or(1.0)
        .max(1.0);
    let thickness = EPSILON * span;

    let mut visited = vec![false; mesh.faces.len()];
    let mut absorbed = 0usize;

    for seed in mesh.face_ids() {
        if visited[seed] {
            continue;
        }
        let region = grow(mesh, &edges, &normals, &mut visited, seed, limit, thickness);
        if region.len() < 2 {
            continue;
        }
        let Some(corners) = boundary_loop(mesh, &region) else {
            continue;
        };
        let smooth = region.iter().any(|face| mesh.faces[*face].smooth);
        let material = mesh.faces[seed].material;
        mesh.faces[seed] = Face {
            corners,
            material,
            smooth,
        };
        for face in region {
            if face != seed {
                mesh.faces[face].corners.clear();
                absorbed += 1;
            }
        }
    }
    absorbed
}

fn grow(
    mesh: &EditableMesh,
    edges: &EdgeMap,
    normals: &[Vec3],
    visited: &mut [bool],
    seed: usize,
    limit: f32,
    thickness: f32,
) -> Vec<usize> {
    let normal = normals[seed];
    if !normal.is_finite() || normal.length_squared() < 0.5 {
        visited[seed] = true;
        return Vec::new();
    }
    let origin = mesh.face_centroid(seed);
    let mut region = vec![seed];
    let mut queue = vec![seed];
    visited[seed] = true;

    while let Some(face) = queue.pop() {
        let corners = &mesh.faces[face].corners;
        for index in 0..corners.len() {
            let from = corners[index].vertex;
            let to = corners[(index + 1) % corners.len()].vertex;
            let key = asterune_geometry::EdgeKey::new(from, to);
            let uses = edges.uses(key);
            if uses.len() != 2 || uses[0].forward == uses[1].forward {
                continue;
            }
            let Some(other) = edges.across(key, face as u32).map(|face| face as usize) else {
                continue;
            };
            if visited[other] || !mesh.is_face(other) {
                continue;
            }
            if normals[other].dot(normal) < limit {
                continue;
            }
            let off_plane = mesh.faces[other]
                .vertices()
                .map(|vertex| (mesh.positions[vertex as usize] - origin).dot(normal).abs())
                .fold(0.0f32, f32::max);
            if off_plane > thickness {
                continue;
            }
            visited[other] = true;
            region.push(other);
            queue.push(other);
        }
    }
    region
}

fn boundary_loop(mesh: &EditableMesh, region: &[usize]) -> Option<Vec<Corner>> {
    let inside: std::collections::HashSet<usize> = region.iter().copied().collect();
    let mut outgoing: HashMap<u32, (u32, Corner)> = HashMap::new();
    let mut directed: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();

    for face in region {
        let corners = &mesh.faces[*face].corners;
        for index in 0..corners.len() {
            let from = corners[index].vertex;
            let to = corners[(index + 1) % corners.len()].vertex;
            directed.insert((from, to));
        }
    }
    for face in region {
        let corners = &mesh.faces[*face].corners;
        for index in 0..corners.len() {
            let from = corners[index].vertex;
            let to = corners[(index + 1) % corners.len()].vertex;
            if directed.contains(&(to, from)) {
                continue;
            }
            if outgoing.insert(from, (to, corners[index])).is_some() {
                return None;
            }
        }
    }
    let _ = inside;

    let start = *outgoing.keys().min()?;
    let mut loop_corners = Vec::with_capacity(outgoing.len());
    let mut at = start;
    for _ in 0..outgoing.len() {
        let (next, corner) = *outgoing.get(&at)?;
        loop_corners.push(corner);
        at = next;
        if at == start {
            break;
        }
    }
    if at != start || loop_corners.len() != outgoing.len() || loop_corners.len() < 3 {
        return None;
    }
    Some(loop_corners)
}

pub fn from_triangles(
    positions: &[Vec3],
    uvs: &[glam::Vec2],
    indices: &[u32],
    material: u16,
    weld: f32,
) -> EditableMesh {
    from_triangles_with_normals(positions, uvs, &[], indices, material, weld)
}

pub fn from_triangles_with_normals(
    positions: &[Vec3],
    uvs: &[glam::Vec2],
    normals: &[Vec3],
    indices: &[u32],
    material: u16,
    weld: f32,
) -> EditableMesh {
    let points = Points {
        positions,
        uvs,
        normals,
        colors: &[],
    };
    welded(points, indices, material, weld, |_, _| true).0
}

#[derive(Clone, Copy)]
pub struct Points<'a> {
    pub positions: &'a [Vec3],
    pub uvs: &'a [glam::Vec2],
    pub normals: &'a [Vec3],
    pub colors: &'a [[f32; 4]],
}

pub fn welded(
    points: Points,
    indices: &[u32],
    material: u16,
    weld: f32,
    alike: impl Fn(u32, u32) -> bool,
) -> (EditableMesh, Vec<u32>) {
    let Points {
        positions,
        uvs,
        normals,
        colors,
    } = points;
    let mut mesh = EditableMesh::with_capacity(positions.len(), indices.len() / 3);
    let mut sources: Vec<u32> = Vec::with_capacity(positions.len());
    let mut lookup: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
    let cell = if weld.is_finite() {
        weld.max(f32::MIN_POSITIVE)
    } else {
        EPSILON
    };
    let squared = cell * cell;
    let mut remap: Vec<u32> = Vec::with_capacity(positions.len());

    for (source, position) in (0u32..).zip(positions) {
        if !position.is_finite() {
            remap.push(u32::MAX);
            continue;
        }
        let key = (
            (position.x / cell).floor() as i64,
            (position.y / cell).floor() as i64,
            (position.z / cell).floor() as i64,
        );
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(x) = key.0.checked_add(dx) else {
                        continue;
                    };
                    let Some(y) = key.1.checked_add(dy) else {
                        continue;
                    };
                    let Some(z) = key.2.checked_add(dz) else {
                        continue;
                    };
                    let Some(bucket) = lookup.get(&(x, y, z)) else {
                        continue;
                    };
                    for candidate in bucket {
                        if mesh.positions[*candidate as usize].distance_squared(*position)
                            <= squared
                            && alike(sources[*candidate as usize], source)
                        {
                            found = Some(*candidate);
                            break 'search;
                        }
                    }
                }
            }
        }
        let index = match found {
            Some(index) => index,
            None => {
                let index = mesh.add_vertex(*position);
                sources.push(source);
                lookup.entry(key).or_default().push(index);
                index
            }
        };
        remap.push(index);
    }

    let uv_of =
        |index: u32| -> glam::Vec2 { uvs.get(index as usize).copied().unwrap_or(glam::Vec2::ZERO) };
    for triangle in indices.as_chunks::<3>().0 {
        if triangle.iter().any(|index| {
            remap
                .get(*index as usize)
                .is_none_or(|mapped| *mapped == u32::MAX)
        }) {
            continue;
        }
        let corners: Vec<Corner> = triangle
            .iter()
            .map(|index| Corner {
                vertex: remap[*index as usize],
                uv: uv_of(*index),
                normal: normals.get(*index as usize).copied(),
                uv2: None,
                seam: false,
                color: colors.get(*index as usize).copied(),
            })
            .collect();
        if corners[0].vertex == corners[1].vertex
            || corners[1].vertex == corners[2].vertex
            || corners[0].vertex == corners[2].vertex
        {
            continue;
        }
        mesh.push_face(Face {
            corners,
            material,
            smooth: true,
        });
    }
    (mesh, sources)
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;

    fn split_quad() -> EditableMesh {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        from_triangles(&positions, &[], &[0, 1, 2, 0, 2, 3], 0, EPSILON)
    }

    fn split_grid(cells: u32) -> EditableMesh {
        let side = cells + 1;
        let mut positions = Vec::new();
        for y in 0..side {
            for x in 0..side {
                positions.push(Vec3::new(x as f32, y as f32, 0.0));
            }
        }
        let mut indices = Vec::new();
        for y in 0..cells {
            for x in 0..cells {
                let base = y * side + x;
                indices.extend_from_slice(&[base, base + 1, base + side + 1]);
                indices.extend_from_slice(&[base, base + side + 1, base + side]);
            }
        }
        from_triangles(&positions, &[], &indices, 0, EPSILON)
    }

    #[test]
    fn coplanar_triangles_merge_to_quad() {
        let mut mesh = split_quad();
        assert_eq!(mesh.face_count(), 2);
        assert_eq!(merge_coplanar(&mut mesh, 1.0), 1);
        assert_eq!(mesh.face_count(), 1);
        let vertices: Vec<u32> = mesh.faces[0].vertices().collect();
        assert_eq!(vertices.len(), 4);
        assert_eq!(
            vertices
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            4,
            "the loop visits each corner once"
        );
    }

    #[test]
    fn merged_quad_bakes_same_triangles() {
        let mut merged = split_quad();
        merge_coplanar(&mut merged, 1.0);
        assert_eq!(merged.triangle_count(), 2);
        assert_eq!(
            split_quad().bake().indices.len(),
            merged.bake().indices.len()
        );
    }

    #[test]
    fn non_coplanar_triangles_not_merged() {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 1.0),
        ];
        let mut mesh = from_triangles(&positions, &[], &[0, 1, 2, 0, 2, 3], 0, EPSILON);
        assert_eq!(merge_coplanar(&mut mesh, 1.0), 0);
        assert_eq!(mesh.face_count(), 2);
    }

    #[test]
    fn coplanar_grid_merges_to_one_face() {
        let mut mesh = split_grid(2);
        assert_eq!(mesh.face_count(), 8);
        merge_coplanar(&mut mesh, 1.0);
        assert_eq!(mesh.face_count(), 1, "one flat sheet is one face");
        assert_eq!(mesh.faces[0].corners.len(), 8);
    }

    #[test]
    fn split_cube_merges_to_six_faces() {
        let corners = [
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(1.0, -1.0, -1.0),
            Vec3::new(1.0, 1.0, -1.0),
            Vec3::new(-1.0, 1.0, -1.0),
            Vec3::new(-1.0, -1.0, 1.0),
            Vec3::new(1.0, -1.0, 1.0),
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(-1.0, 1.0, 1.0),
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
            indices.extend_from_slice(&[quad[0], quad[1], quad[2]]);
            indices.extend_from_slice(&[quad[0], quad[2], quad[3]]);
        }
        let mut mesh = from_triangles(&corners, &[], &indices, 0, EPSILON);
        assert_eq!(mesh.face_count(), 12);
        merge_coplanar(&mut mesh, 1.0);
        assert_eq!(mesh.face_count(), 6, "a cube is six faces");
        assert_eq!(mesh.vertex_count(), 8);
        assert!(
            mesh.faces
                .iter()
                .all(|face| face.is_empty() || face.len() == 4)
        );
    }

    #[test]
    fn plane_with_hole_not_merged() {
        let side = 4u32;
        let mut positions = Vec::new();
        for y in 0..side {
            for x in 0..side {
                positions.push(Vec3::new(x as f32, y as f32, 0.0));
            }
        }
        let mut indices = Vec::new();
        for y in 0..3u32 {
            for x in 0..3u32 {
                if x == 1 && y == 1 {
                    continue;
                }
                let base = y * side + x;
                indices.extend_from_slice(&[base, base + 1, base + side + 1]);
                indices.extend_from_slice(&[base, base + side + 1, base + side]);
            }
        }
        let mut mesh = from_triangles(&positions, &[], &indices, 0, EPSILON);
        let before = mesh.face_count();
        assert_eq!(merge_coplanar(&mut mesh, 1.0), 0, "a ring is not one loop");
        assert_eq!(mesh.face_count(), before);
    }

    #[test]
    fn cylinder_facets_not_merged() {
        let sides = 24u32;
        let mut positions = Vec::new();
        for index in 0..sides {
            let angle = index as f32 / sides as f32 * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            positions.push(Vec3::new(cos, -1.0, sin));
            positions.push(Vec3::new(cos, 1.0, sin));
        }
        let mut indices = Vec::new();
        for index in 0..sides {
            let a = index * 2;
            let b = a + 1;
            let c = ((index + 1) % sides) * 2;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, d]);
            indices.extend_from_slice(&[a, d, b]);
        }
        let mut mesh = from_triangles(&positions, &[], &indices, 0, EPSILON);
        merge_coplanar(&mut mesh, 20.0);
        assert_eq!(
            mesh.face_count(),
            sides as usize,
            "each side is one quad and the tube is still round"
        );
    }

    #[test]
    fn weld_joins_split_seam() {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let mut mesh = from_triangles(&positions, &[], &[0, 1, 2, 3, 4, 5], 0, EPSILON);
        assert_eq!(mesh.vertex_count(), 4, "six positions, four places");
        merge_coplanar(&mut mesh, 1.0);
        assert_eq!(mesh.face_count(), 1);
    }

    #[test]
    fn weld_preserves_uv_seam() {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let uvs = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.5, 0.5),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let mesh = from_triangles(&positions, &uvs, &[0, 1, 2, 3, 4, 5], 0, EPSILON);
        assert_eq!(mesh.vertex_count(), 4);
        assert_ne!(
            mesh.faces[0].corners[0].uv, mesh.faces[1].corners[0].uv,
            "one position, two texture coordinates"
        );
    }

    #[test]
    fn degenerate_triangle_dropped() {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, EPSILON / 4.0),
        ];
        let mesh = from_triangles(&positions, &[], &[0, 1, 2], 0, EPSILON);
        assert_eq!(mesh.face_count(), 0);
    }

    #[test]
    fn out_of_range_triangle_dropped() {
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let mesh = from_triangles(&positions, &[], &[0, 1, 99], 0, EPSILON);
        assert_eq!(mesh.face_count(), 0);
    }
}
