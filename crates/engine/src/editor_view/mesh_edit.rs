use asterune_game_core::instance::geometry::{EdgeKey, EditableMesh, MeshFace};
use glam::{Quat, Vec3};

use crate::render::OverlayVertex;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MeshElement {
    Vertex,
    Edge,
    #[default]
    Face,
}

impl MeshElement {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "Vertex" | "vertex" => Some(Self::Vertex),
            "Edge" | "edge" => Some(Self::Edge),
            "Face" | "face" => Some(Self::Face),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MeshPlacement {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl MeshPlacement {
    pub fn to_world(self, point: Vec3) -> Vec3 {
        self.position + self.rotation * (point * self.scale)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshSelection {
    pub part: u64,
    pub mode: MeshElement,
    pub faces: Vec<usize>,
    pub edges: Vec<EdgeKey>,
    pub vertices: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshHit {
    pub face: usize,
    pub vertex: u32,
    pub edge: EdgeKey,
    pub point: Vec3,
    pub distance: f32,
}

pub fn ray_hit(
    mesh: &EditableMesh,
    placement: MeshPlacement,
    origin: Vec3,
    direction: Vec3,
) -> Option<MeshHit> {
    let direction = direction.normalize_or_zero();
    if direction == Vec3::ZERO {
        return None;
    }
    let mut best: Option<MeshHit> = None;
    for (index, face) in mesh.live_faces() {
        let corners: Vec<Vec3> = face
            .corners
            .iter()
            .map(|corner| placement.to_world(mesh.positions[corner.vertex as usize]))
            .collect();
        for slice in 1..corners.len() - 1 {
            let Some(distance) = triangle_hit(
                origin,
                direction,
                corners[0],
                corners[slice],
                corners[slice + 1],
            ) else {
                continue;
            };
            if best.is_some_and(|best| best.distance <= distance) {
                continue;
            }
            let point = origin + direction * distance;
            let (vertex, edge) = nearest_parts(mesh, placement, face, point);
            best = Some(MeshHit {
                face: index,
                vertex,
                edge,
                point,
                distance,
            });
        }
    }
    best
}

fn nearest_parts(
    mesh: &EditableMesh,
    placement: MeshPlacement,
    face: &MeshFace,
    point: Vec3,
) -> (u32, EdgeKey) {
    let count = face.corners.len();
    let at = |slot: usize| placement.to_world(mesh.positions[face.corners[slot].vertex as usize]);
    let mut vertex = face.corners[0].vertex;
    let mut vertex_distance = f32::INFINITY;
    let mut edge = EdgeKey::new(face.corners[0].vertex, face.corners[1 % count].vertex);
    let mut edge_distance = f32::INFINITY;
    for slot in 0..count {
        let current = at(slot);
        let distance = current.distance_squared(point);
        if distance < vertex_distance {
            vertex_distance = distance;
            vertex = face.corners[slot].vertex;
        }
        let next = at((slot + 1) % count);
        let distance = point_to_segment(point, current, next);
        if distance < edge_distance {
            edge_distance = distance;
            edge = EdgeKey::new(
                face.corners[slot].vertex,
                face.corners[(slot + 1) % count].vertex,
            );
        }
    }
    (vertex, edge)
}

fn point_to_segment(point: Vec3, from: Vec3, to: Vec3) -> f32 {
    let along = to - from;
    let length = along.length_squared();
    if length <= f32::EPSILON {
        return point.distance_squared(from);
    }
    let t = ((point - from).dot(along) / length).clamp(0.0, 1.0);
    point.distance_squared(from + along * t)
}

fn triangle_hit(origin: Vec3, direction: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    const EPSILON: f32 = 1.0e-7;
    let edge1 = b - a;
    let edge2 = c - a;
    let across = direction.cross(edge2);
    let determinant = edge1.dot(across);
    if determinant.abs() < EPSILON {
        return None;
    }
    let inverse = 1.0 / determinant;
    let to_origin = origin - a;
    let u = to_origin.dot(across) * inverse;
    if !(-EPSILON..=1.0 + EPSILON).contains(&u) {
        return None;
    }
    let along = to_origin.cross(edge1);
    let v = direction.dot(along) * inverse;
    if v < -EPSILON || u + v > 1.0 + EPSILON {
        return None;
    }
    let distance = edge2.dot(along) * inverse;
    (distance > EPSILON).then_some(distance)
}

pub struct MeshOverlayStyle {
    pub idle: [f32; 4],
    pub selected: [f32; 4],
    pub seam: [f32; 4],
}

impl Default for MeshOverlayStyle {
    fn default() -> Self {
        Self {
            idle: [0.55, 0.60, 0.72, 0.55],
            selected: [1.0, 0.72, 0.20, 1.0],
            seam: [1.0, 0.28, 0.28, 1.0],
        }
    }
}

const VERTEX_MARK: f32 = 0.014;

pub fn mesh_marks(
    mesh: &EditableMesh,
    placement: MeshPlacement,
    selection: &MeshSelection,
    style: &MeshOverlayStyle,
    out: &mut Vec<OverlayVertex>,
) {
    let at = |vertex: u32| placement.to_world(mesh.positions[vertex as usize]);
    let line = |from: Vec3, to: Vec3, colour: [f32; 4], out: &mut Vec<OverlayVertex>| {
        out.push(OverlayVertex::new(from, colour));
        out.push(OverlayVertex::new(to, colour));
    };

    let seams = mesh.seams();
    for edge in mesh.edges() {
        let colour = if seams.contains(&edge) {
            style.seam
        } else {
            style.idle
        };
        line(at(edge.0), at(edge.1), colour, out);
    }
    match selection.mode {
        MeshElement::Vertex => {
            for vertex in mesh.used_vertices() {
                let selected = selection.vertices.contains(&vertex);
                let colour = if selected { style.selected } else { style.idle };
                let arm = if selected {
                    VERTEX_MARK * 1.6
                } else {
                    VERTEX_MARK
                };
                let centre = at(vertex);
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    line(centre - axis * arm, centre + axis * arm, colour, out);
                }
            }
        }
        MeshElement::Edge => {
            for edge in &selection.edges {
                if (edge.0 as usize) < mesh.vertex_slots()
                    && (edge.1 as usize) < mesh.vertex_slots()
                {
                    line(at(edge.0), at(edge.1), style.selected, out);
                }
            }
        }
        MeshElement::Face => {
            for face in &selection.faces {
                if !mesh.is_face(*face) {
                    continue;
                }
                for edge in mesh.face_edges(*face) {
                    line(at(edge.0), at(edge.1), style.selected, out);
                }
                let centre = placement.to_world(mesh.face_centroid(*face));
                let normal = placement.rotation * mesh.face_normal(*face);
                let reach = (mesh.face_area(*face).sqrt() * 0.18).clamp(0.04, 0.6);
                for corner in mesh.faces[*face].corners.iter() {
                    let towards = (at(corner.vertex) - centre).normalize_or_zero() * reach;
                    line(centre, centre + towards, style.selected, out);
                }
                line(centre, centre + normal * reach, style.selected, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::instance::GeometryComponent;
    use asterune_game_core::instance::object::Shape;

    use super::*;

    fn cube() -> EditableMesh {
        GeometryComponent::from_shape(Shape::Block, Vec3::splat(2.0))
            .mesh()
            .clone()
    }

    fn placed() -> MeshPlacement {
        MeshPlacement {
            position: Vec3::new(0.0, 5.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    #[test]
    fn ray_from_above_hits_top_face() {
        let mesh = cube();
        let hit = ray_hit(&mesh, placed(), Vec3::new(0.0, 20.0, 0.0), Vec3::NEG_Y)
            .expect("a ray straight down meets the cube");
        assert!(
            mesh.face_normal(hit.face).dot(Vec3::Y) > 0.99,
            "the top one"
        );
        assert!((hit.point - Vec3::new(0.0, 6.0, 0.0)).length() < 1.0e-3);
        assert!(
            mesh.faces[hit.face]
                .vertices()
                .any(|vertex| vertex == hit.vertex)
        );
        assert!(mesh.face_edges(hit.face).contains(&hit.edge));
    }

    #[test]
    fn ray_hit_picks_nearest_corner() {
        let mesh = cube();
        let hit = ray_hit(&mesh, placed(), Vec3::new(0.9, 20.0, 0.9), Vec3::NEG_Y)
            .expect("still on the top face");
        let corner = mesh.positions[hit.vertex as usize];
        assert!(
            corner.x > 0.0 && corner.z > 0.0 && corner.y > 0.0,
            "{corner}"
        );
    }

    #[test]
    fn ray_miss_returns_none() {
        assert!(ray_hit(&cube(), placed(), Vec3::new(40.0, 20.0, 0.0), Vec3::NEG_Y).is_none());
    }

    #[test]
    fn mesh_marks_draw_seams_in_colour() {
        let mut mesh = cube();
        let edge = mesh.edges()[0];
        mesh.set_seams(&[edge], true);
        let style = MeshOverlayStyle::default();
        let mut lines = Vec::new();
        let bare = MeshSelection {
            part: 1,
            mode: MeshElement::Face,
            ..MeshSelection::default()
        };
        mesh_marks(&mesh, placed(), &bare, &style, &mut lines);
        let red: Vec<_> = lines
            .iter()
            .filter(|vertex| vertex.color == style.seam)
            .collect();
        assert_eq!(red.len(), 2, "one seam, one line");
        let ends = [
            placed().to_world(mesh.positions[edge.0 as usize]),
            placed().to_world(mesh.positions[edge.1 as usize]),
        ];
        assert!(
            red.iter().all(|vertex| ends
                .iter()
                .any(|end| end.distance(Vec3::from(vertex.position)) < 1e-5)),
            "along that edge"
        );
    }

    #[test]
    fn mesh_marks_wireframe_and_selection() {
        let mesh = cube();
        let style = MeshOverlayStyle::default();
        let mut lines = Vec::new();
        let bare = MeshSelection {
            part: 1,
            mode: MeshElement::Face,
            ..MeshSelection::default()
        };
        mesh_marks(&mesh, placed(), &bare, &style, &mut lines);
        assert_eq!(lines.len(), 24);

        let mut selected = lines.len();
        lines.clear();
        let picked = MeshSelection {
            faces: vec![0],
            ..bare.clone()
        };
        mesh_marks(&mesh, placed(), &picked, &style, &mut lines);
        selected = lines.len() - selected;
        assert!(selected > 0, "a picked face adds its outline and its cross");
        assert!(
            lines.iter().any(|vertex| vertex.color == style.selected),
            "in the colour that says it is picked"
        );
    }

    #[test]
    fn vertex_mode_marks_corners() {
        let mesh = cube();
        let mut lines = Vec::new();
        mesh_marks(
            &mesh,
            placed(),
            &MeshSelection {
                part: 1,
                mode: MeshElement::Vertex,
                ..MeshSelection::default()
            },
            &MeshOverlayStyle::default(),
            &mut lines,
        );
        assert_eq!(lines.len(), 24 + 8 * 3 * 2);
    }
}
