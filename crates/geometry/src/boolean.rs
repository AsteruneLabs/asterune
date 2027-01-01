use std::collections::HashMap;

use glam::{Vec2, Vec3};

use crate::mesh::{Corner, EdgeKey, EdgeMap, EditableMesh, Face};

const PLANE_EPSILON: f32 = 1.0e-4;

#[derive(
    Clone, Copy, Debug, Default, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum BooleanOp {
    #[default]
    Union = 0,
    Difference = 1,
    Intersection = 2,
}

impl BooleanOp {
    pub fn name(self) -> &'static str {
        match self {
            BooleanOp::Union => "Union",
            BooleanOp::Difference => "Difference",
            BooleanOp::Intersection => "Intersection",
        }
    }

    pub fn from_index(index: u8) -> Self {
        match index {
            1 => BooleanOp::Difference,
            2 => BooleanOp::Intersection,
            _ => BooleanOp::Union,
        }
    }
}

pub fn boolean(
    subject: &EditableMesh,
    operand: &EditableMesh,
    op: BooleanOp,
    cut_material: Option<u16>,
) -> EditableMesh {
    if subject.is_empty() {
        return match op {
            BooleanOp::Union => operand.clone(),
            _ => EditableMesh::new(),
        };
    }
    if operand.is_empty() {
        return match op {
            BooleanOp::Intersection => EditableMesh::new(),
            _ => subject.clone(),
        };
    }

    let mut first = polygons_of(subject, None);
    let mut second = polygons_of(operand, cut_material);
    let smooth_angle = subject.smooth_angle;

    let polygons = match op {
        BooleanOp::Union => {
            let mut a = Node::build(std::mem::take(&mut first));
            let mut b = Node::build(std::mem::take(&mut second));
            a.clip_to(&b);
            b.clip_to(&a);
            b.invert();
            b.clip_to(&a);
            b.invert();
            a.add(b.into_polygons());
            a.into_polygons()
        }
        BooleanOp::Difference => {
            let mut a = Node::build(std::mem::take(&mut first));
            let mut b = Node::build(std::mem::take(&mut second));
            a.invert();
            a.clip_to(&b);
            b.clip_to(&a);
            b.invert();
            b.clip_to(&a);
            b.invert();
            a.add(b.into_polygons());
            a.invert();
            a.into_polygons()
        }
        BooleanOp::Intersection => {
            let mut a = Node::build(std::mem::take(&mut first));
            let mut b = Node::build(std::mem::take(&mut second));
            a.invert();
            b.clip_to(&a);
            b.invert();
            a.clip_to(&b);
            b.clip_to(&a);
            a.add(b.into_polygons());
            a.invert();
            a.into_polygons()
        }
    };

    let mut result = mesh_of(polygons, smooth_angle);
    result.weld(crate::EPSILON);
    result.drop_degenerate_faces();
    merge_coplanar(&mut result);
    result.compact();
    result
}

pub fn slice(mesh: &EditableMesh, point: Vec3, normal: Vec3) -> (EditableMesh, EditableMesh) {
    let plane = Plane {
        normal: normal.normalize_or(Vec3::Y),
        distance: normal.normalize_or(Vec3::Y).dot(point),
    };
    let mut front = Vec::new();
    let mut back = Vec::new();
    let mut coplanar_front = Vec::new();
    let mut coplanar_back = Vec::new();
    for polygon in polygons_of(mesh, None) {
        plane.split(
            polygon,
            &mut coplanar_front,
            &mut coplanar_back,
            &mut front,
            &mut back,
        );
    }
    front.append(&mut coplanar_front);
    back.append(&mut coplanar_back);
    let mut ahead = mesh_of(front, mesh.smooth_angle);
    let mut behind = mesh_of(back, mesh.smooth_angle);
    for half in [&mut ahead, &mut behind] {
        half.weld(crate::EPSILON);
        half.drop_degenerate_faces();
        merge_coplanar(half);
        half.compact();
    }
    (ahead, behind)
}

#[derive(Clone, Debug)]
struct Polygon {
    vertices: [BooleanVertex; 3],
    plane: Plane,
    material: u16,
    smooth: bool,
}

#[derive(Clone, Copy, Debug)]
struct BooleanVertex {
    position: Vec3,
    uv: Vec2,
}

impl BooleanVertex {
    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            position: self.position.lerp(other.position, t),
            uv: self.uv.lerp(other.uv, t),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Plane {
    normal: Vec3,
    distance: f32,
}

const COPLANAR: u8 = 0;
const FRONT: u8 = 1;
const BACK: u8 = 2;
const SPANNING: u8 = 3;

impl Plane {
    fn of(triangle: &[BooleanVertex; 3]) -> Option<Self> {
        let normal = (triangle[1].position - triangle[0].position)
            .cross(triangle[2].position - triangle[0].position);
        if normal.length_squared() <= f32::MIN_POSITIVE {
            return None;
        }
        let normal = normal.normalize();
        Some(Self {
            normal,
            distance: normal.dot(triangle[0].position),
        })
    }

    fn flip(&mut self) {
        self.normal = -self.normal;
        self.distance = -self.distance;
    }

    fn split(
        &self,
        polygon: Polygon,
        coplanar_front: &mut Vec<Polygon>,
        coplanar_back: &mut Vec<Polygon>,
        front: &mut Vec<Polygon>,
        back: &mut Vec<Polygon>,
    ) {
        let mut kind = 0u8;
        let mut kinds = [COPLANAR; 3];
        for (index, vertex) in polygon.vertices.iter().enumerate() {
            let gap = self.normal.dot(vertex.position) - self.distance;
            let this = if gap < -PLANE_EPSILON {
                BACK
            } else if gap > PLANE_EPSILON {
                FRONT
            } else {
                COPLANAR
            };
            kind |= this;
            kinds[index] = this;
        }

        match kind {
            COPLANAR => {
                if self.normal.dot(polygon.plane.normal) > 0.0 {
                    coplanar_front.push(polygon);
                } else {
                    coplanar_back.push(polygon);
                }
            }
            FRONT => front.push(polygon),
            BACK => back.push(polygon),
            _ => {
                let mut ahead: Vec<BooleanVertex> = Vec::with_capacity(4);
                let mut behind: Vec<BooleanVertex> = Vec::with_capacity(4);
                for index in 0..3 {
                    let next = (index + 1) % 3;
                    let (here, there) = (polygon.vertices[index], polygon.vertices[next]);
                    if kinds[index] != BACK {
                        ahead.push(here);
                    }
                    if kinds[index] != FRONT {
                        behind.push(here);
                    }
                    if (kinds[index] | kinds[next]) == SPANNING {
                        let numerator = self.distance - self.normal.dot(here.position);
                        let denominator = self.normal.dot(there.position - here.position);
                        let t = (numerator / denominator).clamp(0.0, 1.0);
                        let cut = here.lerp(there, t);
                        ahead.push(cut);
                        behind.push(cut);
                    }
                }
                fan(&ahead, &polygon, front);
                fan(&behind, &polygon, back);
            }
        }
    }
}

fn fan(vertices: &[BooleanVertex], parent: &Polygon, out: &mut Vec<Polygon>) {
    if vertices.len() < 3 {
        return;
    }
    for index in 1..vertices.len() - 1 {
        out.push(Polygon {
            vertices: [vertices[0], vertices[index], vertices[index + 1]],
            plane: parent.plane,
            material: parent.material,
            smooth: parent.smooth,
        });
    }
}

#[derive(Debug, Default)]
struct Node {
    nodes: Vec<Cell>,
}

#[derive(Debug, Default)]
struct Cell {
    plane: Option<Plane>,
    polygons: Vec<Polygon>,
    front: Option<u32>,
    back: Option<u32>,
}

impl Node {
    fn build(polygons: Vec<Polygon>) -> Self {
        let mut tree = Self {
            nodes: vec![Cell::default()],
        };
        tree.add(polygons);
        tree
    }

    fn add(&mut self, polygons: Vec<Polygon>) {
        if polygons.is_empty() {
            return;
        }
        let mut work = vec![(0u32, polygons)];
        while let Some((index, polygons)) = work.pop() {
            if polygons.is_empty() {
                continue;
            }
            let cell = &mut self.nodes[index as usize];
            if cell.plane.is_none() {
                cell.plane = Some(polygons[0].plane);
            }
            let plane = cell.plane.expect("just set");
            let mut front = Vec::new();
            let mut back = Vec::new();
            let mut coplanar_front = Vec::new();
            let mut coplanar_back = Vec::new();
            for polygon in polygons {
                plane.split(
                    polygon,
                    &mut coplanar_front,
                    &mut coplanar_back,
                    &mut front,
                    &mut back,
                );
            }
            let cell = &mut self.nodes[index as usize];
            cell.polygons.append(&mut coplanar_front);
            cell.polygons.append(&mut coplanar_back);

            if !front.is_empty() {
                let child = match self.nodes[index as usize].front {
                    Some(existing) => existing,
                    None => {
                        self.nodes.push(Cell::default());
                        let child = (self.nodes.len() - 1) as u32;
                        self.nodes[index as usize].front = Some(child);
                        child
                    }
                };
                work.push((child, front));
            }
            if !back.is_empty() {
                let child = match self.nodes[index as usize].back {
                    Some(existing) => existing,
                    None => {
                        self.nodes.push(Cell::default());
                        let child = (self.nodes.len() - 1) as u32;
                        self.nodes[index as usize].back = Some(child);
                        child
                    }
                };
                work.push((child, back));
            }
        }
    }

    fn invert(&mut self) {
        for cell in &mut self.nodes {
            if let Some(plane) = cell.plane.as_mut() {
                plane.flip();
            }
            for polygon in &mut cell.polygons {
                polygon.vertices.swap(1, 2);
                polygon.plane.flip();
            }
            std::mem::swap(&mut cell.front, &mut cell.back);
        }
    }

    fn clip_to(&mut self, other: &Node) {
        for index in 0..self.nodes.len() {
            let polygons = std::mem::take(&mut self.nodes[index].polygons);
            self.nodes[index].polygons = other.clip(polygons);
        }
    }

    fn clip(&self, polygons: Vec<Polygon>) -> Vec<Polygon> {
        if self.nodes.is_empty() || self.nodes[0].plane.is_none() {
            return polygons;
        }
        let mut kept = Vec::with_capacity(polygons.len());
        let mut work = vec![(0u32, polygons)];
        while let Some((index, polygons)) = work.pop() {
            if polygons.is_empty() {
                continue;
            }
            let cell = &self.nodes[index as usize];
            let Some(plane) = cell.plane else {
                kept.extend(polygons);
                continue;
            };
            let mut front = Vec::new();
            let mut back = Vec::new();
            let mut coplanar_front = Vec::new();
            let mut coplanar_back = Vec::new();
            for polygon in polygons {
                plane.split(
                    polygon,
                    &mut coplanar_front,
                    &mut coplanar_back,
                    &mut front,
                    &mut back,
                );
            }
            front.append(&mut coplanar_front);
            back.append(&mut coplanar_back);
            match cell.front {
                Some(child) => work.push((child, front)),
                None => kept.extend(front),
            }
            if let Some(child) = cell.back {
                work.push((child, back))
            }
        }
        kept
    }

    fn into_polygons(self) -> Vec<Polygon> {
        self.nodes
            .into_iter()
            .flat_map(|cell| cell.polygons)
            .collect()
    }
}

fn polygons_of(mesh: &EditableMesh, material: Option<u16>) -> Vec<Polygon> {
    let triangles = mesh.triangulated();
    let mut polygons = Vec::with_capacity(triangles.faces.len());
    for (_, face) in triangles.live_faces() {
        let vertices = [
            BooleanVertex {
                position: triangles.positions[face.corners[0].vertex as usize],
                uv: face.corners[0].uv,
            },
            BooleanVertex {
                position: triangles.positions[face.corners[1].vertex as usize],
                uv: face.corners[1].uv,
            },
            BooleanVertex {
                position: triangles.positions[face.corners[2].vertex as usize],
                uv: face.corners[2].uv,
            },
        ];
        let Some(plane) = Plane::of(&vertices) else {
            continue;
        };
        polygons.push(Polygon {
            vertices,
            plane,
            material: material.unwrap_or(face.material),
            smooth: face.smooth,
        });
    }
    polygons
}

fn mesh_of(polygons: Vec<Polygon>, smooth_angle: f32) -> EditableMesh {
    let mut mesh = EditableMesh::with_capacity(polygons.len() * 3, polygons.len());
    mesh.smooth_angle = smooth_angle;
    for polygon in polygons {
        let corners = polygon
            .vertices
            .iter()
            .map(|vertex| {
                let index = mesh.add_vertex(vertex.position);
                Corner::new(index, vertex.uv)
            })
            .collect();
        mesh.push_face(Face {
            corners,
            material: polygon.material,
            smooth: polygon.smooth,
        });
    }
    mesh
}

fn merge_coplanar(mesh: &mut EditableMesh) {
    loop {
        let edges = EdgeMap::build(mesh);
        let normals: Vec<Vec3> = (0..mesh.faces.len())
            .map(|face| mesh.face_normal(face))
            .collect();
        let mut merged_into: Vec<Option<usize>> = vec![None; mesh.faces.len()];
        let mut any = false;

        let mut candidates: Vec<(EdgeKey, u32, u32)> = edges
            .iter()
            .filter_map(|(key, uses)| match uses {
                [first, second] => Some((key, first.face, second.face)),
                _ => None,
            })
            .collect();
        candidates.sort_unstable();

        for (edge, first, second) in candidates {
            let (first, second) = (first as usize, second as usize);
            if merged_into[first].is_some() || merged_into[second].is_some() {
                continue;
            }
            if mesh.faces[first].material != mesh.faces[second].material
                || mesh.faces[first].smooth != mesh.faces[second].smooth
                || normals[first].dot(normals[second]) < 1.0 - PLANE_EPSILON
            {
                continue;
            }
            let Some(joined) = join_across(mesh, first, second, edge) else {
                continue;
            };
            if !is_convex(mesh, &joined, normals[first]) {
                continue;
            }
            mesh.faces[first].corners = joined;
            merged_into[second] = Some(first);
            any = true;
        }

        if !any {
            return;
        }
        let mut index = 0;
        mesh.faces.retain(|_| {
            let keep = merged_into[index].is_none();
            index += 1;
            keep
        });
    }
}

fn join_across(
    mesh: &EditableMesh,
    first: usize,
    second: usize,
    edge: EdgeKey,
) -> Option<Vec<Corner>> {
    let left = &mesh.faces[first].corners;
    let right = &mesh.faces[second].corners;
    let start = left
        .iter()
        .position(|corner| corner.vertex == edge.0 || corner.vertex == edge.1)?;
    let after = (start + 1) % left.len();
    if !edge.contains(left[after].vertex) || left[start].vertex == left[after].vertex {
        return None;
    }
    let mirror = right
        .iter()
        .position(|corner| corner.vertex == left[after].vertex)?;
    if right[(mirror + 1) % right.len()].vertex != left[start].vertex {
        return None;
    }

    let mut joined = Vec::with_capacity(left.len() + right.len() - 2);
    for offset in 0..left.len() {
        joined.push(left[(after + offset) % left.len()]);
    }
    for offset in 1..right.len() {
        let corner = right[(mirror + offset) % right.len()];
        if corner.vertex == left[start].vertex {
            continue;
        }
        joined.push(corner);
    }
    let mut seen: HashMap<u32, ()> = HashMap::with_capacity(joined.len());
    for corner in &joined {
        if seen.insert(corner.vertex, ()).is_some() {
            return None;
        }
    }
    (joined.len() >= 3).then_some(joined)
}

fn is_convex(mesh: &EditableMesh, corners: &[Corner], normal: Vec3) -> bool {
    let count = corners.len();
    for index in 0..count {
        let previous = mesh.positions[corners[(index + count - 1) % count].vertex as usize];
        let current = mesh.positions[corners[index].vertex as usize];
        let next = mesh.positions[corners[(index + 1) % count].vertex as usize];
        if (current - previous).cross(next - current).dot(normal) < -PLANE_EPSILON {
            return false;
        }
    }
    true
}
