use glam::{Vec2, Vec3};
use rayon::prelude::*;

use crate::bvh::Bvh;
use crate::mesh::{Corner, EditableMesh, Face};
use crate::{BooleanOp, boolean};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Pattern {
    #[default]
    Voronoi,
    Clustered,
    Slices,
    Points,
}

impl Pattern {
    pub const ALL: [Pattern; 4] = [Self::Voronoi, Self::Clustered, Self::Slices, Self::Points];

    pub fn name(self) -> &'static str {
        match self {
            Self::Voronoi => "Voronoi",
            Self::Clustered => "Clustered",
            Self::Slices => "Slices",
            Self::Points => "Points",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub pattern: Pattern,
    pub pieces: u32,
    pub seed: u64,
    pub points: Vec<Vec3>,
    pub inside: u16,
    pub inside_uv_scale: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pattern: Pattern::Voronoi,
            pieces: 24,
            seed: 1,
            points: Vec::new(),
            inside: 1,
            inside_uv_scale: 1.0,
        }
    }
}

pub const MAX_PIECES: u32 = 512;

#[derive(Clone, Debug)]
pub struct Piece {
    pub mesh: EditableMesh,
    pub centre: Vec3,
}

pub fn fracture(
    mesh: &EditableMesh,
    settings: &Settings,
    stop: &(dyn Fn(f32) -> bool + Sync),
) -> Result<Vec<Piece>, String> {
    let (low, high) = mesh.bounds().ok_or("the mesh is empty")?;
    let size = (high - low).max(Vec3::splat(1.0e-3));
    let margin = size * 0.05 + Vec3::splat(1.0e-3);
    let start = Cell::cuboid(low - margin, high + margin);
    let cells = match settings.pattern {
        Pattern::Slices => slices(&start, settings, size),
        pattern => {
            let sites = sites(mesh, settings, pattern, low, high)?;
            voronoi(&start, &sites)
        }
    };
    let total = cells.len().max(1) as f32;
    let done = std::sync::atomic::AtomicUsize::new(0);
    let pieces: Vec<Option<Piece>> = cells
        .par_iter()
        .map(|cell| {
            let count = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if stop(count as f32 / total) {
                return Err("stopped".to_owned());
            }
            let mut operand = cell.mesh();
            operand.project_box_uvs(settings.inside_uv_scale.max(1.0e-3));
            let piece = boolean(
                mesh,
                &operand,
                BooleanOp::Intersection,
                Some(settings.inside),
            );
            if piece.is_empty() || piece.volume().abs() < size.x * size.y * size.z * 1.0e-6 {
                return Ok(None);
            }
            let (low, high) = piece.bounds().expect("not empty");
            Ok(Some(Piece {
                centre: (low + high) * 0.5,
                mesh: piece,
            }))
        })
        .collect::<Result<_, String>>()?;
    let pieces: Vec<Piece> = pieces.into_iter().flatten().collect();
    if pieces.is_empty() {
        return Err("no piece holds any of the mesh".to_owned());
    }
    Ok(pieces)
}

pub fn split_inside(piece: &EditableMesh, inside: u16) -> (EditableMesh, EditableMesh) {
    let mut outer = piece.clone();
    let mut cut = piece.clone();
    outer.faces.retain(|face| face.material != inside);
    cut.faces.retain(|face| face.material == inside);
    outer.compact();
    cut.compact();
    (outer, cut)
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u64 << 24) as f32
    }

    fn within(&mut self, low: Vec3, high: Vec3) -> Vec3 {
        low + (high - low) * Vec3::new(self.next(), self.next(), self.next())
    }

    fn normal(&mut self) -> f32 {
        let (a, b) = (self.next().max(1.0e-7), self.next());
        (-2.0 * a.ln()).sqrt() * (std::f32::consts::TAU * b).cos()
    }

    fn direction(&mut self) -> Vec3 {
        Vec3::new(self.normal(), self.normal(), self.normal()).normalize_or(Vec3::Y)
    }
}

fn random(seed: u64) -> Random {
    Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
}

fn inside(bvh: &Bvh, point: Vec3, far: f32) -> bool {
    let crossings = |direction: Vec3| {
        let mut count = 0;
        let mut from = point;
        let mut left = far;
        while let Some(hit) = bvh.closest(from, direction, left) {
            count += 1;
            let step = hit.distance + 1.0e-4;
            from += direction * step;
            left -= step;
            if count > 64 || left <= 0.0 {
                break;
            }
        }
        count
    };
    let directions = [
        Vec3::new(0.577, 0.577, 0.577),
        Vec3::new(-0.6, 0.0, 0.8),
        Vec3::new(0.0, -0.8, -0.6),
    ];
    directions
        .into_iter()
        .filter(|&direction| crossings(direction) % 2 == 1)
        .count()
        >= 2
}

fn sites(
    mesh: &EditableMesh,
    settings: &Settings,
    pattern: Pattern,
    low: Vec3,
    high: Vec3,
) -> Result<Vec<Vec3>, String> {
    let wanted = settings.pieces.clamp(2, MAX_PIECES) as usize;
    let within = |point: &Vec3| point.cmpge(low).all() && point.cmple(high).all();
    if pattern == Pattern::Points {
        let points: Vec<Vec3> = settings
            .points
            .iter()
            .copied()
            .filter(within)
            .take(MAX_PIECES as usize)
            .collect();
        if points.len() < 2 {
            return Err("place at least two fracture points inside it".to_owned());
        }
        return Ok(points);
    }
    let baked = mesh.bake();
    let positions: Vec<Vec3> = baked
        .vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position))
        .collect();
    let bvh = Bvh::build(&positions, &baked.indices);
    let far = (high - low).length() * 2.0;
    let mut random = random(settings.seed);
    let guides: Vec<Vec3> = {
        let given: Vec<Vec3> = settings.points.iter().copied().filter(within).collect();
        if given.is_empty() {
            vec![(low + high) * 0.5]
        } else {
            given
        }
    };
    let spread = (high - low).max_element() * 0.15;
    let mut sites = Vec::with_capacity(wanted);
    let mut tries = 0;
    while sites.len() < wanted && tries < wanted * 200 {
        tries += 1;
        let candidate = if pattern == Pattern::Clustered && random.next() < 0.75 {
            let guide = guides[(random.next() * guides.len() as f32) as usize % guides.len()];
            guide + Vec3::new(random.normal(), random.normal(), random.normal()) * spread
        } else {
            random.within(low, high)
        };
        if within(&candidate) && inside(&bvh, candidate, far) {
            sites.push(candidate);
        }
    }
    while sites.len() < wanted {
        sites.push(random.within(low, high));
    }
    Ok(sites)
}

fn voronoi(start: &Cell, sites: &[Vec3]) -> Vec<Cell> {
    sites
        .par_iter()
        .enumerate()
        .filter_map(|(index, &site)| {
            let mut cell = start.clone();
            let mut others: Vec<(f32, Vec3)> = sites
                .iter()
                .enumerate()
                .filter(|&(other, &point)| other != index && point.distance_squared(site) > 1.0e-10)
                .map(|(_, &point)| (point.distance_squared(site), point))
                .collect();
            others.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (distance_squared, other) in others {
                let reach = cell.reach(site);
                if distance_squared > 4.0 * reach * reach {
                    break;
                }
                let normal = (other - site).normalize();
                cell = cell.clip(normal, normal.dot((site + other) * 0.5))?;
            }
            Some(cell)
        })
        .collect()
}

fn slices(start: &Cell, settings: &Settings, size: Vec3) -> Vec<Cell> {
    let wanted = settings.pieces.clamp(2, MAX_PIECES) as usize;
    let mut random = random(settings.seed);
    let mut cells = vec![start.clone()];
    let jitter = size.min_element() * 0.15;
    while cells.len() < wanted {
        let (largest, _) = cells
            .iter()
            .enumerate()
            .map(|(index, cell)| (index, cell.volume()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .expect("one cell at least");
        let cell = cells.swap_remove(largest);
        let centre = cell.centre();
        let point = centre + random.direction() * jitter * random.next();
        let normal = random.direction();
        let distance = normal.dot(point);
        match (cell.clip(normal, distance), cell.clip(-normal, -distance)) {
            (Some(a), Some(b)) => {
                cells.push(a);
                cells.push(b);
            }
            _ => {
                cells.push(cell);
                if cells.len() == 1 {
                    break;
                }
            }
        }
    }
    cells
}

#[derive(Clone, Debug)]
struct Cell {
    faces: Vec<Vec<Vec3>>,
}

impl Cell {
    fn cuboid(low: Vec3, high: Vec3) -> Self {
        let corner = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { high.x } else { low.x },
                if y { high.y } else { low.y },
                if z { high.z } else { low.z },
            )
        };
        let quad = |a, b, c, d| vec![a, b, c, d];
        Self {
            faces: vec![
                quad(
                    corner(true, false, false),
                    corner(true, true, false),
                    corner(true, true, true),
                    corner(true, false, true),
                ),
                quad(
                    corner(false, false, false),
                    corner(false, false, true),
                    corner(false, true, true),
                    corner(false, true, false),
                ),
                quad(
                    corner(false, true, false),
                    corner(false, true, true),
                    corner(true, true, true),
                    corner(true, true, false),
                ),
                quad(
                    corner(false, false, false),
                    corner(true, false, false),
                    corner(true, false, true),
                    corner(false, false, true),
                ),
                quad(
                    corner(false, false, true),
                    corner(true, false, true),
                    corner(true, true, true),
                    corner(false, true, true),
                ),
                quad(
                    corner(false, false, false),
                    corner(false, true, false),
                    corner(true, true, false),
                    corner(true, false, false),
                ),
            ],
        }
    }

    fn points(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.faces.iter().flatten().copied()
    }

    fn centre(&self) -> Vec3 {
        let (sum, count) = self
            .points()
            .fold((Vec3::ZERO, 0.0_f32), |(sum, count), point| {
                (sum + point, count + 1.0)
            });
        sum / count.max(1.0)
    }

    fn reach(&self, from: Vec3) -> f32 {
        self.points()
            .map(|point| point.distance(from))
            .fold(0.0, f32::max)
    }

    fn volume(&self) -> f32 {
        let origin = self.centre();
        self.faces
            .iter()
            .map(|face| {
                (1..face.len().saturating_sub(1))
                    .map(|i| {
                        (face[0] - origin).dot((face[i] - origin).cross(face[i + 1] - origin)) / 6.0
                    })
                    .sum::<f32>()
            })
            .sum::<f32>()
            .abs()
    }

    fn clip(&self, normal: Vec3, distance: f32) -> Option<Self> {
        const EPSILON: f32 = 1.0e-6;
        let mut faces = Vec::with_capacity(self.faces.len() + 1);
        let mut cut = Vec::new();
        for face in &self.faces {
            let mut kept = Vec::with_capacity(face.len() + 1);
            for (index, &point) in face.iter().enumerate() {
                let next = face[(index + 1) % face.len()];
                let (here, there) = (normal.dot(point) - distance, normal.dot(next) - distance);
                if here <= EPSILON {
                    kept.push(point);
                }
                if (here < -EPSILON && there > EPSILON) || (here > EPSILON && there < -EPSILON) {
                    let crossing = point + (next - point) * (here / (here - there));
                    kept.push(crossing);
                    cut.push(crossing);
                } else if here.abs() <= EPSILON {
                    cut.push(point);
                }
            }
            if kept.len() >= 3 {
                faces.push(kept);
            }
        }
        if faces.is_empty() {
            return None;
        }
        if cut.len() >= 3 {
            let middle = cut.iter().copied().sum::<Vec3>() / cut.len() as f32;
            let across = normal.any_orthonormal_vector();
            let up = normal.cross(across);
            cut.sort_by(|a, b| {
                let (a, b) = (*a - middle, *b - middle);
                a.dot(up)
                    .atan2(a.dot(across))
                    .total_cmp(&b.dot(up).atan2(b.dot(across)))
            });
            cut.dedup_by(|a, b| a.distance_squared(*b) < 1.0e-10);
            if cut.len() >= 3 {
                faces.push(cut);
            }
        }
        let cell = Self { faces };
        (cell.volume() > 1.0e-9).then_some(cell)
    }

    fn mesh(&self) -> EditableMesh {
        let mut mesh = EditableMesh::new();
        for face in &self.faces {
            let corners = face
                .iter()
                .map(|&point| Corner::new(mesh.add_vertex(point), Vec2::ZERO))
                .collect();
            mesh.push_face(Face::new(corners));
        }
        mesh.weld(1.0e-5);
        mesh.drop_degenerate_faces();
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(size: f32) -> EditableMesh {
        crate::part_mesh(crate::Shape::Block, Vec3::splat(size))
    }

    fn go(mesh: &EditableMesh, settings: &Settings) -> Vec<Piece> {
        fracture(mesh, settings, &|_| false).expect("pieces")
    }

    #[test]
    fn voronoi_pieces_fill_cube_without_overlap() {
        let mesh = cube(2.0);
        let pieces = go(
            &mesh,
            &Settings {
                pieces: 12,
                ..Default::default()
            },
        );
        assert_eq!(pieces.len(), 12, "every site inside a cube keeps a piece");
        let total: f32 = pieces.iter().map(|piece| piece.mesh.volume()).sum();
        assert!(
            (total - 8.0).abs() < 0.02,
            "the pieces' volumes add up to the cube's: {total}"
        );
        for piece in &pieces {
            assert!(
                piece.mesh.volume() > 0.0,
                "each piece is closed and wound outward"
            );
        }
    }

    #[test]
    fn cut_faces_use_inside_slot_and_box_uvs() {
        let mesh = cube(2.0);
        let pieces = go(
            &mesh,
            &Settings {
                pieces: 4,
                seed: 7,
                inside: 3,
                inside_uv_scale: 0.5,
                ..Default::default()
            },
        );
        let piece = &pieces[0].mesh;
        let (outer, cut) = split_inside(piece, 3);
        assert!(
            !outer.is_empty() && !cut.is_empty(),
            "a corner piece has both"
        );
        assert!(outer.faces.iter().all(|face| face.material == 0));
        let face = &cut.faces[0];
        let corner = face.corners[0];
        let position = cut.positions[corner.vertex as usize] / 0.5;
        let uv = corner.uv;
        let matches = |a: f32| {
            [position.x, position.y, position.z]
                .iter()
                .any(|p| (p.abs() - a.abs()).abs() < 1.0e-3)
        };
        assert!(
            matches(uv.x) && matches(uv.y),
            "uv {uv} from position {position}"
        );
    }

    #[test]
    fn slice_count_matches_request() {
        let mesh = cube(2.0);
        let pieces = go(
            &mesh,
            &Settings {
                pattern: Pattern::Slices,
                pieces: 5,
                ..Default::default()
            },
        );
        assert_eq!(pieces.len(), 5);
        let total: f32 = pieces.iter().map(|piece| piece.mesh.volume()).sum();
        assert!((total - 8.0).abs() < 0.02, "{total}");
    }

    #[test]
    fn point_fracture_creates_piece_per_seed() {
        let mesh = cube(2.0);
        let points = vec![Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0)];
        let pieces = go(
            &mesh,
            &Settings {
                pattern: Pattern::Points,
                points: points.clone(),
                ..Default::default()
            },
        );
        assert_eq!(pieces.len(), 2);
        for piece in &pieces {
            assert!((piece.mesh.volume() - 4.0).abs() < 1.0e-3);
            assert!(
                (piece.centre.x.abs() - 0.5).abs() < 1.0e-3,
                "{}",
                piece.centre
            );
        }
        assert!(
            fracture(
                &mesh,
                &Settings {
                    pattern: Pattern::Points,
                    points: vec![Vec3::ZERO],
                    ..Default::default()
                },
                &|_| false
            )
            .is_err()
        );
    }

    #[test]
    fn clustered_pieces_are_smaller_near_guide() {
        let mesh = cube(4.0);
        let guide = Vec3::new(1.5, 1.5, 1.5);
        let pieces = go(
            &mesh,
            &Settings {
                pattern: Pattern::Clustered,
                pieces: 40,
                points: vec![guide],
                ..Default::default()
            },
        );
        let (mut near, mut far) = (Vec::new(), Vec::new());
        for piece in &pieces {
            if piece.centre.distance(guide) < 1.5 {
                near.push(piece.mesh.volume())
            } else {
                far.push(piece.mesh.volume())
            }
        }
        let mean = |values: &[f32]| values.iter().sum::<f32>() / values.len().max(1) as f32;
        assert!(!near.is_empty() && !far.is_empty());
        assert!(
            mean(&near) * 3.0 < mean(&far),
            "near {} far {}",
            mean(&near),
            mean(&far)
        );
    }

    #[test]
    fn fracture_is_deterministic_for_fixed_seed() {
        let mesh = cube(2.0);
        let settings = Settings {
            pieces: 8,
            seed: 42,
            ..Default::default()
        };
        let centres = |pieces: Vec<Piece>| {
            pieces
                .into_iter()
                .map(|piece| piece.centre)
                .collect::<Vec<_>>()
        };
        assert_eq!(centres(go(&mesh, &settings)), centres(go(&mesh, &settings)));
    }

    #[test]
    fn sphere_fracture_preserves_volume() {
        let mesh = crate::part_mesh(crate::Shape::Ball, Vec3::splat(2.0));
        let pieces = go(
            &mesh,
            &Settings {
                pieces: 10,
                seed: 3,
                ..Default::default()
            },
        );
        assert!(
            pieces.len() >= 8,
            "nearly every site inside a ball keeps a piece: {}",
            pieces.len()
        );
        let total: f32 = pieces.iter().map(|piece| piece.mesh.volume()).sum();
        let whole = mesh.volume();
        assert!((total - whole).abs() < whole * 0.01, "{total} of {whole}");
    }

    #[test]
    fn fracture_returns_error_on_cancel() {
        assert!(fracture(&cube(1.0), &Settings::default(), &|_| true).is_err());
    }
}
