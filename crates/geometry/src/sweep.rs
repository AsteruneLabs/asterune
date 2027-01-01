use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::curve::{CurveSample, CurveTable};
use crate::mesh::{Corner, EditableMesh, Face};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SweepProfile {
    #[default]
    Road,
    Pipe,
    Rail,
    Wall,
    Fence,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sweep {
    pub profile: SweepProfile,
    pub width: f32,
    pub height: f32,
    pub sides: u32,
    pub spacing: f32,
    pub texture_length: f32,
}

impl Default for Sweep {
    fn default() -> Self {
        Self {
            profile: SweepProfile::Road,
            width: 4.0,
            height: 0.2,
            sides: 12,
            spacing: 2.0,
            texture_length: 4.0,
        }
    }
}

const MAX_RINGS: usize = 1024;

struct Outline {
    points: Vec<Vec2>,
    smooth: bool,
}

fn rectangle(left: f32, right: f32, bottom: f32, top: f32) -> Outline {
    Outline {
        points: vec![
            Vec2::new(left, bottom),
            Vec2::new(right, bottom),
            Vec2::new(right, top),
            Vec2::new(left, top),
        ],
        smooth: false,
    }
}

impl Sweep {
    fn outlines(&self) -> Vec<Outline> {
        let (w, h) = (self.width.max(0.01), self.height.max(0.01));
        match self.profile {
            SweepProfile::Road => vec![rectangle(-w * 0.5, w * 0.5, -h, 0.0)],
            SweepProfile::Wall => vec![rectangle(-w * 0.5, w * 0.5, 0.0, h)],
            SweepProfile::Pipe => {
                let sides = self.sides.clamp(3, 64);
                vec![Outline {
                    points: (0..sides)
                        .map(|side| {
                            let angle = side as f32 / sides as f32 * std::f32::consts::TAU;
                            Vec2::new(angle.cos(), angle.sin()) * (w * 0.5)
                        })
                        .collect(),
                    smooth: true,
                }]
            }
            SweepProfile::Rail => {
                let bar = (w * 0.08).clamp(0.04, 0.3);
                [-1.0, 1.0]
                    .map(|side: f32| {
                        let centre = side * w * 0.5;
                        rectangle(centre - bar * 0.5, centre + bar * 0.5, 0.0, h)
                    })
                    .into()
            }
            SweepProfile::Fence => {
                let bar = (h * 0.08).clamp(0.04, 0.2);
                let thick = (w * 0.5).clamp(0.02, 0.2);
                [0.4, 0.85]
                    .map(|at: f32| {
                        rectangle(
                            -thick * 0.5,
                            thick * 0.5,
                            h * at - bar * 0.5,
                            h * at + bar * 0.5,
                        )
                    })
                    .into()
            }
        }
    }
}

fn rings(table: &CurveTable) -> Vec<CurveSample> {
    let spans = table.curve().spans().max(1) as f32;
    let spacing = (table.length() / (spans * 16.0)).max(table.length() / MAX_RINGS as f32);
    table.samples(spacing.max(0.01))
}

fn place(sample: &CurveSample, offset: Vec2) -> Vec3 {
    sample.position
        + sample.right() * (offset.x * sample.scale)
        + sample.normal * (offset.y * sample.scale)
}

pub fn sweep(table: &CurveTable, sweep: &Sweep) -> EditableMesh {
    let mut mesh = EditableMesh::new();
    if table.curve().points.len() < 2 || table.length() <= 1e-4 {
        return mesh;
    }
    let closed = table.curve().closed;
    let frames = rings(table);
    let repeat = sweep.texture_length.max(0.01);
    for outline in sweep.outlines() {
        let count = outline.points.len();
        let mut around = vec![0.0_f32; count + 1];
        for j in 0..count {
            around[j + 1] = around[j] + outline.points[j].distance(outline.points[(j + 1) % count]);
        }
        let first = mesh.vertex_slots() as u32;
        for frame in &frames {
            for point in &outline.points {
                mesh.add_vertex(place(frame, *point));
            }
        }
        let ring = |i: usize| first + (i * count) as u32;
        let spans = if closed {
            frames.len()
        } else {
            frames.len() - 1
        };
        for i in 0..spans {
            let next = (i + 1) % frames.len();
            let (v0, v1) = (
                frames[i].distance / repeat,
                if next == 0 {
                    table.length()
                } else {
                    frames[next].distance
                } / repeat,
            );
            for j in 0..count {
                let k = (j + 1) % count;
                let (u0, u1) = (around[j] / repeat, around[j + 1] / repeat);
                let mut face = Face::new(vec![
                    Corner::new(ring(i) + j as u32, Vec2::new(u0, v0)),
                    Corner::new(ring(next) + j as u32, Vec2::new(u0, v1)),
                    Corner::new(ring(next) + k as u32, Vec2::new(u1, v1)),
                    Corner::new(ring(i) + k as u32, Vec2::new(u1, v0)),
                ]);
                face.smooth = outline.smooth;
                mesh.push_face(face);
            }
        }
        if !closed {
            let cap = |ring_start: u32, reversed: bool| {
                let mut corners: Vec<Corner> = outline
                    .points
                    .iter()
                    .enumerate()
                    .map(|(j, point)| Corner::new(ring_start + j as u32, *point / repeat))
                    .collect();
                if reversed {
                    corners.reverse();
                }
                Face::new(corners)
            };
            mesh.push_face(cap(ring(0), false));
            mesh.push_face(cap(ring(frames.len() - 1), true));
        }
    }
    if sweep.profile == SweepProfile::Fence {
        let post = Vec3::new(
            (sweep.width * 0.5).clamp(0.05, 0.3),
            sweep.height.max(0.01),
            (sweep.width * 0.5).clamp(0.05, 0.3),
        );
        for frame in table.samples(sweep.spacing.max(0.2)) {
            let mut block = crate::primitive::block(post);
            let rotation = frame.rotation();
            let base = frame.position + frame.normal * (post.y * 0.5);
            block.transform(glam::Affine3A::from_rotation_translation(rotation, base));
            mesh.append(&block);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{Curve, CurveKind, CurvePoint};

    fn straight(closed: bool) -> CurveTable {
        let points = if closed {
            (0..8)
                .map(|i| {
                    let angle = i as f32 / 8.0 * std::f32::consts::TAU;
                    CurvePoint::at(Vec3::new(angle.cos() * 10.0, 0.0, angle.sin() * 10.0))
                })
                .collect()
        } else {
            vec![
                CurvePoint::at(Vec3::ZERO),
                CurvePoint::at(Vec3::new(10.0, 0.0, 0.0)),
            ]
        };
        Curve::new(CurveKind::CatmullRom, closed, points).table()
    }

    fn of(profile: SweepProfile) -> Sweep {
        Sweep {
            profile,
            ..Sweep::default()
        }
    }

    #[test]
    fn pipe_faces_point_away_from_curve() {
        let table = straight(false);
        let mesh = sweep(&table, &of(SweepProfile::Pipe));
        let mut sides = 0;
        for (face, _) in mesh.live_faces() {
            let centre = mesh.face_centroid(face);
            let normal = mesh.face_normal(face);
            if centre.x > 0.01 && centre.x < 9.99 {
                let out = Vec3::new(0.0, centre.y, centre.z).normalize();
                assert!(
                    normal.dot(out) > 0.9,
                    "a side faces out: {normal} at {centre}"
                );
                sides += 1;
            } else {
                let out = if centre.x < 5.0 { -Vec3::X } else { Vec3::X };
                assert!(
                    normal.dot(out) > 0.99,
                    "a cap faces out: {normal} at {centre}"
                );
            }
        }
        assert!(sides >= 12 * 16, "{sides} side faces");
        let (low, high) = mesh.bounds().unwrap();
        assert!(
            (high.y - 2.0).abs() < 1e-3 && (low.y + 2.0).abs() < 1e-3,
            "{low} {high}"
        );
    }

    #[test]
    fn road_top_lies_on_curve_and_widens_with_scale() {
        let mut curve = Curve::new(
            CurveKind::CatmullRom,
            false,
            vec![
                CurvePoint::at(Vec3::ZERO),
                CurvePoint {
                    scale: 2.0,
                    ..CurvePoint::at(Vec3::new(10.0, 0.0, 0.0))
                },
            ],
        );
        curve.closed = false;
        let mesh = sweep(&curve.table(), &of(SweepProfile::Road));
        let (low, high) = mesh.bounds().unwrap();
        assert!(high.y.abs() < 1e-4, "the top is the curve: {high}");
        assert!(
            (low.y + 0.4).abs() < 1e-3,
            "twice as thick where scale is 2: {low}"
        );
        assert!(
            (high.z - 4.0).abs() < 1e-3 && (low.z + 4.0).abs() < 1e-3,
            "8 m across at the far end: {low} {high}"
        );
        let up = mesh
            .live_faces()
            .filter(|(face, _)| mesh.face_normal(*face).y > 0.99)
            .count();
        assert!(up >= 16, "the top faces up: {up}");
    }

    #[test]
    fn closed_sweep_is_watertight_without_caps() {
        let mesh = sweep(&straight(true), &of(SweepProfile::Wall));
        let mut edges = std::collections::HashMap::new();
        for (_, face) in mesh.live_faces() {
            let vertices: Vec<u32> = face.vertices().collect();
            assert_eq!(vertices.len(), 4, "only side quads");
            for j in 0..4 {
                let (a, b) = (vertices[j], vertices[(j + 1) % 4]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        assert!(
            edges.values().all(|uses| *uses == 2),
            "every edge joins two faces"
        );
    }

    #[test]
    fn fence_posts_follow_curve_length() {
        let mesh = sweep(
            &straight(false),
            &Sweep {
                spacing: 2.5,
                height: 1.2,
                ..of(SweepProfile::Fence)
            },
        );
        let posts = mesh
            .live_faces()
            .filter(|(face, _)| {
                mesh.face_normal(*face).y > 0.99 && (mesh.face_centroid(*face).y - 1.2).abs() < 1e-3
            })
            .count();
        assert_eq!(posts, 5, "a post every 2.5 m over 10 m, both ends");
    }

    #[test]
    fn short_curve_skips_sweep() {
        let table = Curve::new(CurveKind::Bezier, false, vec![CurvePoint::at(Vec3::ZERO)]).table();
        assert_eq!(sweep(&table, &Sweep::default()).face_count(), 0);
    }
}
