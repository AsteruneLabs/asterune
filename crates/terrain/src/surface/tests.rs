use std::collections::{HashMap, HashSet};

use asterune_core_types::terrain::features::Feature;
use asterune_core_types::terrain::shapes::Shape;
use asterune_core_types::terrain::{MaterialRule, TerrainMaterial};

use super::*;
use crate::compose::Mix;
use crate::compose::tests::{everything, ground, slope};

fn ball(center: Vec3, radius: f32) -> TerrainField {
    let mut field = TerrainField::new();
    let shape = Shape::Ball { center, radius };
    field.set_features(vec![Feature::new(
        1,
        FeatureKind::Solid {
            shape,
            cut: false,
            blend: 0.0,
        },
    )]);
    field
}

fn chunks_in(level: u8, min: Vec3, max: Vec3) -> Vec<ChunkId> {
    let size = ChunkId::size(level);
    let (low, high) = (
        (min / size).floor().as_ivec3(),
        (max / size).floor().as_ivec3(),
    );
    let mut out = Vec::new();
    for y in low.y..=high.y {
        for z in low.z..=high.z {
            for x in low.x..=high.x {
                out.push(ChunkId::new(level, IVec3::new(x, y, z)));
            }
        }
    }
    out
}

#[derive(Default)]
struct Soup {
    triangles: Vec<[IVec3; 3]>,
}

impl Soup {
    fn add(&mut self, id: ChunkId, mesh: &SurfaceMesh, settled: bool) {
        let steps = 1 << id.level;
        let corner = |vertex: u16| {
            let vertex = &mesh.vertices[vertex as usize];
            let cells = if settled {
                vertex.settled_cells()
            } else {
                vertex.cells()
            };
            (cells * FRACTION).as_ivec3() * steps + id.at * CHUNK_CELLS * FRACTION as i32 * steps
        };
        let triangles = mesh.indices.as_chunks::<3>().0;
        self.triangles
            .extend(triangles.iter().map(|triangle| triangle.map(corner)));
    }

    fn rim(&self) -> usize {
        let mut edges: HashMap<([i32; 3], [i32; 3]), i32> = HashMap::new();
        for triangle in &self.triangles {
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                let (a, b) = (triangle[a].to_array(), triangle[b].to_array());
                match a.cmp(&b) {
                    std::cmp::Ordering::Less => *edges.entry((a, b)).or_default() += 1,
                    std::cmp::Ordering::Greater => *edges.entry((b, a)).or_default() -= 1,
                    std::cmp::Ordering::Equal => {}
                }
            }
        }
        edges.values().filter(|count| **count != 0).count()
    }

    fn volume(&self) -> f64 {
        let unit = f64::from(QUARTER / FRACTION);
        self.triangles
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|at| at.as_dvec3() * unit);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }
}

#[test]
fn same_lod_chunks_form_closed_sphere() {
    let (center, radius) = (Vec3::new(1.3, -0.7, 7.9), 6.0);
    let field = ball(center, radius);
    let mut soup = Soup::default();
    let reach = Vec3::splat(radius + 1.0);
    for id in chunks_in(0, center - reach, center + reach) {
        let mesh = mesh_chunk(&field, id);
        for vertex in &mesh.vertices {
            let out = id.origin() + vertex.cells() * QUARTER - center;
            assert!((out.length() - radius).abs() < 0.02, "{}", out.length());
            assert!(vertex.normal().dot(out.normalize()) > 0.995);
        }
        soup.add(id, &mesh, false);
    }
    assert_eq!(soup.rim(), 0);
    let exact = 4.0 / 3.0 * std::f64::consts::PI * f64::from(radius).powi(3);
    assert!((soup.volume() / exact - 1.0).abs() < 0.01, "faces outward");
}

#[test]
fn adjacent_lods_meet_without_gaps() {
    for level in 0..3 {
        let center = Vec3::new(2.2, 0.6, -1.4);
        let radius = 7.0 * (1 << level) as f32;
        let field = ball(center, radius);
        let reach = Vec3::splat(radius + 2.0);
        let mut soup = Soup::default();
        for id in chunks_in(level + 1, center - reach, center + reach) {
            if id.at.x < 0 {
                soup.add(id, &mesh_chunk(&field, id), false);
            } else {
                for child in id.children() {
                    soup.add(child, &mesh_chunk(&field, child), true);
                }
            }
        }
        assert!(soup.triangles.len() > 1000);
        assert_eq!(soup.rim(), 0, "level {level}");
    }
}

#[test]
fn settled_chunk_matches_parent_coverage() {
    let field = everything();
    for id in chunks_in(1, Vec3::splat(-20.0), Vec3::splat(20.0)) {
        let mut soup = Soup::default();
        for child in id.children() {
            soup.add(child, &mesh_chunk(&field, child), true);
        }
        let mut parent = Soup::default();
        parent.add(id, &mesh_chunk(&field, id), false);
        soup.triangles
            .extend(parent.triangles.iter().map(|[a, b, c]| [*a, *c, *b]));
        assert_eq!(soup.rim(), 0, "{id:?}");
    }
}

#[test]
fn surface_spans_include_all_nonempty_chunks() {
    let field = everything();
    for level in 0..3 {
        let mut meshed = 0;
        let mut skipped = 0;
        let edge = Vec3::new(30.0, 90.0, 30.0);
        for id in chunks_in(level, -edge, edge) {
            let (min, max) = id.bounds();
            let spans = surface_spans(&field, Vec2::new(min.x, min.z), Vec2::new(max.x, max.z));
            let low = min.y - ChunkId::cell(level);
            if spans.iter().any(|span| span.0 <= max.y && span.1 >= low) {
                meshed += 1;
                continue;
            }
            skipped += 1;
            assert!(mesh_chunk(&field, id).is_empty(), "{id:?}");
        }
        assert!(meshed > 0 && skipped > 0, "{meshed}, {skipped}");
    }
}

#[test]
fn ground_boundary_closes_after_last_sample() {
    let field = ground(1, |_, _| 2.1);
    let chunk = |x, y| mesh_chunk(&field, ChunkId::new(0, IVec3::new(x, y, 0)));
    let wall = chunk(7, -1);
    assert!(!wall.is_empty(), "solid from the side");
    assert!(chunk(6, -1).is_empty() && chunk(8, 0).is_empty());
    assert!(wall.min.x >= 63.0 && wall.max.x <= 64.0);
    for vertex in &wall.vertices {
        assert!(vertex.normal().x > 0.9);
        assert_eq!(vertex.material(), 5, "what lies under the landscape");
    }
    let spans = surface_spans(&field, Vec2::new(56.0, 0.0), Vec2::new(64.0, 8.0));
    assert!(spans[0].0 < -20.0, "{spans:?}");
}

#[test]
fn boundary_wall_preserves_material_at_distance() {
    let field = ground(1, |_, _| 2.1);
    for level in 1..5 {
        let side = ChunkId::size(level);
        let at = IVec3::new((63.5 / side) as i32, -1, 0);
        let wall = mesh_chunk(&field, ChunkId::new(level, at));
        assert!(!wall.is_empty(), "level {level}");
        for vertex in &wall.vertices {
            assert_ne!(vertex.material(), 0, "level {level}");
            assert_ne!(vertex.parent_material(), 0, "level {level}");
        }
    }
}

#[test]
fn chunk_indices_fit_index_type() {
    let mut field = TerrainField::new();
    crate::compose::tests::put_brick(
        &mut field,
        asterune_core_types::terrain::tiles::Layer::Under,
        0,
        IVec3::ZERO,
        |at| {
            (
                if (at.x + at.y + at.z) % 2 == 0 {
                    -2.0
                } else {
                    0.0
                },
                3,
            )
        },
    );
    let mesh = mesh_chunk(&field, ChunkId::new(0, IVec3::ZERO));
    let used: HashSet<u16> = mesh.indices.iter().copied().collect();
    assert_eq!(used.len(), mesh.vertices.len(), "every vertex is used");
    assert!(CELLS.pow(3) < usize::from(u16::MAX));
    assert!(mesh.vertices.iter().all(|vertex| vertex.material() == 3));
}

#[test]
fn vertex_splits_preserve_material_weights() {
    let field = ground(1, |_, _| 2.1);
    let samples = chunk_samples(&field, ChunkId::new(0, IVec3::ZERO));
    let share = |point: Vec3| 0.5 + 0.5 * (point.x * 3.0).sin();
    let band = |point: Vec3| 1 + point.z.div_euclid(1.7) as u8 % 3;
    let origin = samples.position(IVec3::splat(BEFORE));
    let around = |origin, size, stride| compose(&field, origin, size, stride);
    let mesh = mesh_samples(&samples, None, around, |point, _| {
        let mut mix = Mix::default();
        mix.add(band(point), share(point));
        mix.add(7, 1.0 - share(point));
        Ground {
            mix,
            flow: share(point),
            sediment: 0.0,
        }
    });
    let mut lists = HashSet::new();
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let corners = triangle.map(|index| mesh.vertices[index as usize]);
        assert_eq!(corners[0].materials, corners[1].materials);
        assert_eq!(corners[0].materials, corners[2].materials);
        lists.insert(corners[0].materials);
        for corner in corners {
            let held = |shares: [u8; 4], point: Vec3| {
                assert_eq!(
                    shares.iter().map(|share| u32::from(*share)).sum::<u32>(),
                    255
                );
                let slot = corner.materials.iter().position(|m| *m == band(point));
                let held = slot.map_or(0.0, |slot| f32::from(shares[slot]) / 255.0);
                assert!(
                    (held - share(point)).abs() < 0.03,
                    "{held} {}",
                    share(point)
                );
            };
            let point = origin + corner.cells() * QUARTER;
            held(corner.own_shares(), point);
            held(
                corner.parent_shares(),
                origin + corner.parent_cells() * QUARTER,
            );
            assert!((f32::from(corner.traits[0]) / 255.0 - share(point)).abs() < 0.01);
        }
    }
    assert!(lists.len() >= 3, "{lists:?}");
}

#[test]
fn neighboring_chunks_agree_on_seam_materials() {
    let mut field = ground(2, |x, z| (x * 0.2).sin() + z * 0.05);
    field.edit_palette(|palette| {
        palette.rules.push(MaterialRule {
            material: TerrainMaterial::ROCK,
            slope: Some([6.0, 90.0]),
            ..MaterialRule::default()
        });
    });
    for level in 0..3 {
        let seam = |x: i32| {
            let id = ChunkId::new(level, IVec3::new(x, 0, 0));
            let mesh = mesh_chunk(&field, id);
            let edge = ChunkId::size(level);
            mesh.vertices
                .iter()
                .map(|vertex| {
                    let at = id.origin() + vertex.cells() * ChunkId::cell(level);
                    let rock = vertex
                        .materials
                        .iter()
                        .position(|m| *m == TerrainMaterial::ROCK.index())
                        .map_or(0, |slot| vertex.own_shares()[slot]);
                    ((at * 1024.0).round().as_ivec3(), rock)
                })
                .filter(|(at, _)| (at.x as f32 / 1024.0 - edge).abs() < ChunkId::cell(level))
                .collect::<HashMap<_, _>>()
        };
        let (left, right) = (seam(0), seam(1));
        let shared: Vec<_> = left.keys().filter(|at| right.contains_key(*at)).collect();
        assert!(shared.len() > 8, "{level}: {}", shared.len());
        for at in shared {
            assert!(left[at].abs_diff(right[at]) <= 2, "{level} {at}");
        }
    }
}

#[test]
fn distant_rock_lighting_tracks_slope() {
    let field = slope(1.6, TerrainMaterial::ROCK);
    let faces = Vec3::new(-1.6, 1.0, 0.0).normalize();
    let least = |level: u8| {
        let high = Vec3::new(12.0, 24.0, 12.0);
        chunks_in(level, Vec3::splat(-12.0), high)
            .into_iter()
            .flat_map(|id| {
                let vertices = mesh_chunk(&field, id).vertices.into_iter();
                vertices.map(move |vertex| {
                    (
                        id.origin() + vertex.cells() * ChunkId::cell(id.level),
                        vertex,
                    )
                })
            })
            .filter(|(at, _)| at.x.abs() < 12.0 && at.z.abs() < 12.0)
            .map(|(_, vertex)| vertex.normal().dot(faces))
            .fold(1.0, f32::min)
    };
    assert!(least(0) < 0.9, "blocks show up close: {}", least(0));
    assert!(least(3) > 0.98, "{}", least(3));
}

#[test]
fn settled_rock_matches_next_lod_triangles() {
    let field = slope(1.6, TerrainMaterial::ROCK);
    for level in 0..5 {
        let (mut coarse, mut settled) = (Soup::default(), Soup::default());
        for y in -1..2 {
            let id = ChunkId::new(level + 1, IVec3::new(0, y, 0));
            coarse.add(id, &mesh_chunk(&field, id), false);
            for child in id.children() {
                settled.add(child, &mesh_chunk(&field, child), true);
            }
        }
        let least = (FRACTION * (1 << level) as f32).powi(2) * 1e-3;
        let shown = |soup: &Soup| -> HashSet<[[i32; 3]; 3]> {
            let area = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).length() * 0.5;
            soup.triangles
                .iter()
                .filter(|triangle| area(triangle.map(|at| at.as_vec3())) > least)
                .map(|triangle| {
                    let mut corners = triangle.map(|at| at.to_array());
                    let first = (0..3).min_by_key(|i| corners[*i]).unwrap_or(0);
                    corners.rotate_left(first);
                    corners
                })
                .collect()
        };
        let (coarse, settled) = (shown(&coarse), shown(&settled));
        let apart = coarse.symmetric_difference(&settled).count();
        assert!(coarse.len() > 500, "level {level}: {}", coarse.len());
        assert_eq!(apart, 0, "level {level}: of {}", coarse.len());
    }
}

#[test]
fn settled_rock_matches_next_lod_lighting() {
    let field = slope(1.6, TerrainMaterial::ROCK);
    for level in 0..4 {
        let coarse = ChunkId::new(level + 1, IVec3::ZERO);
        let place = |id: ChunkId, cells: Vec3| {
            (id.origin() / QUARTER * FRACTION + cells * (FRACTION * (1 << id.level) as f32))
                .as_ivec3()
        };
        let lit: HashMap<IVec3, Vec3> = mesh_chunk(&field, coarse)
            .vertices
            .iter()
            .map(|vertex| (place(coarse, vertex.cells()), vertex.normal()))
            .collect();
        let mut met = 0;
        for id in coarse.children() {
            for vertex in mesh_chunk(&field, id).vertices {
                if vertex.parent & FOLDS != 0 {
                    continue;
                }
                if let Some(normal) = lit.get(&place(id, vertex.parent_cells())) {
                    let settled = from_octahedral(vertex.parent_normal);
                    assert!(settled.dot(*normal) > 0.999, "level {level}");
                    met += 1;
                }
            }
        }
        assert!(met > 200, "level {level}: {met}");
    }
}

#[test]
fn normals_survive_packing() {
    for normal in [
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::new(0.3, -0.9, 0.2),
        Vec3::new(-0.6, 0.1, -0.7),
    ] {
        let normal = normal.normalize();
        assert!(from_octahedral(to_octahedral(normal)).distance(normal) < 1e-3);
    }
}
