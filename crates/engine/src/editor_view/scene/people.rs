use std::f32::consts::{PI, TAU};
use std::rc::Rc;

use asterune_game_core::enums::MATERIAL_GLOW;
use glam::{EulerRot, Mat4, Quat, Vec3};

use super::{EditorScene, PersonMark};
use crate::mesh::{Vertex, sphere};
use crate::render::{Geometry, Gfx, GpuMesh};

const HEAD: f32 = 0.3;
const LEAST_PIXELS: f32 = 26.0;
const MOST: f32 = 25.0;
const NEAR: f32 = 0.6;
const FADE: f32 = 1.6;
const DEPTH: f32 = 0.66;
const LEAN: f32 = 0.35;

const PIECES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Puff {
    Round,
    Clover,
    Flower,
    Ghost,
    Square,
    Bean,
}

impl Puff {
    pub const ALL: [Puff; 6] = [
        Puff::Round,
        Puff::Clover,
        Puff::Flower,
        Puff::Ghost,
        Puff::Square,
        Puff::Bean,
    ];

    pub fn of(shape: u8) -> Self {
        Self::ALL[shape as usize % Self::ALL.len()]
    }

    pub fn radius(self, angle: f32) -> f32 {
        let (sin, cos) = angle.sin_cos();
        match self {
            Puff::Round => 1.0,
            Puff::Clover => 0.9 - 0.13 * (4.0 * angle).cos(),
            Puff::Flower => 0.88 + 0.14 * (5.0 * (angle - PI / 2.0)).cos(),
            Puff::Square => 0.98 / (cos.abs().powi(5) + sin.abs().powi(5)).powf(0.2),
            Puff::Ghost => {
                if sin >= 0.0 {
                    return 0.96;
                }
                let bottom = 1.18;
                let rounded = |depth: f32| {
                    0.96 / (cos.abs().powi(4) + (sin * 0.96 / depth).abs().powi(4)).powf(0.25)
                };
                let reach = rounded(bottom);
                let x = cos * reach;
                rounded(bottom - 0.09 * (1.0 + (x * 3.0 * PI).cos()))
            }
            Puff::Bean => (1.0 + 0.06 * (3.0 * angle + PI / 2.0).cos()) * (1.0 - 0.1 * sin * sin),
        }
    }

    pub fn mesh(self) -> (Vec<Vertex>, Vec<u32>) {
        const AROUND: u32 = 72;
        const RINGS: u32 = 24;
        let mut positions = Vec::with_capacity(((RINGS + 1) * AROUND) as usize);
        let mut uvs = Vec::with_capacity(positions.capacity());
        for ring in 0..=RINGS {
            let phi = ring as f32 / RINGS as f32 * PI;
            for step in 0..AROUND {
                let angle = step as f32 / AROUND as f32 * TAU;
                let reach = self.radius(angle) * phi.sin();
                positions.push(Vec3::new(
                    reach * angle.cos(),
                    reach * angle.sin(),
                    -DEPTH * phi.cos(),
                ));
                uvs.push([
                    step as f32 / AROUND as f32 * 4.0,
                    ring as f32 / RINGS as f32 * 2.0,
                ]);
            }
        }
        let at = |ring: u32, step: u32| ring * AROUND + step % AROUND;
        let mut indices = Vec::with_capacity((RINGS * AROUND * 6) as usize);
        for ring in 0..RINGS {
            for step in 0..AROUND {
                let (a, b) = (at(ring, step), at(ring, step + 1));
                let (c, d) = (at(ring + 1, step), at(ring + 1, step + 1));
                indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        let mut normals = vec![Vec3::ZERO; positions.len()];
        for face in indices.as_chunks::<3>().0 {
            let [a, b, c] = [face[0], face[1], face[2]].map(|index| index as usize);
            let normal = (positions[b] - positions[a]).cross(positions[c] - positions[a]);
            for corner in [a, b, c] {
                normals[corner] += normal;
            }
        }
        let vertices = positions
            .iter()
            .zip(&normals)
            .zip(&uvs)
            .map(|((position, normal), uv)| {
                let normal = normal.normalize_or(Vec3::Z);
                let shade = shade(normal);
                Vertex {
                    position: position.to_array(),
                    normal: normal.to_array(),
                    uv: *uv,
                    color: Vertex::linear_color([shade, shade, shade, 1.0]),
                    ..Vertex::PLAIN
                }
            })
            .collect();
        (vertices, indices)
    }

    pub fn face_at(self, x: f32, y: f32) -> f32 {
        let reach = self.radius(y.atan2(x));
        let share = ((x * x + y * y).sqrt() / reach).min(1.0);
        DEPTH * (1.0 - share * share).sqrt()
    }
}

fn shade(normal: Vec3) -> f32 {
    let light = Vec3::new(-0.35, 0.75, -0.55).normalize();
    let lit = normal.dot(light).max(0.0);
    let facing = (-normal.z).max(0.0);
    (SHADE_LOW + (SHADE_HIGH - SHADE_LOW) * (0.7 * lit + 0.3 * facing)).min(1.0)
}

const SHADE_LOW: f32 = 0.3;
const SHADE_HIGH: f32 = 0.62;

pub(super) struct AvatarShapes {
    bodies: Vec<Rc<Geometry>>,
    ball: Rc<Geometry>,
}

impl AvatarShapes {
    fn new(gfx: &Gfx) -> Self {
        let (vertices, indices) = sphere(24, 12);
        Self {
            bodies: Puff::ALL
                .iter()
                .map(|puff| {
                    let (vertices, indices) = puff.mesh();
                    Geometry::new(gfx, &vertices, &indices)
                })
                .collect(),
            ball: Geometry::new(gfx, &vertices, &indices),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AvatarPose {
    pub position: Vec3,
    pub rotation: Quat,
    pub gaze: f32,
    pub radius: f32,
    pub opacity: f32,
}

pub fn avatar_pose(
    eye: Vec3,
    rotation: Quat,
    viewer: Vec3,
    pixels_per_metre: f32,
    faded: f32,
) -> Option<AvatarPose> {
    let distance = eye.distance(viewer);
    if distance < NEAR {
        return None;
    }
    let least = LEAST_PIXELS * 0.5 * distance / pixels_per_metre.max(1e-3);
    let radius = HEAD.max(least).min(MOST);
    let opacity = ((distance - NEAR) / FADE).clamp(0.0, 1.0) * faded.clamp(0.0, 1.0);
    let (yaw, pitch, _) = rotation.normalize().to_euler(EulerRot::YXZ);
    (opacity > 0.01).then_some(AvatarPose {
        position: eye,
        rotation: Quat::from_euler(EulerRot::YXZ, yaw, pitch * LEAN, 0.0),
        gaze: (pitch / (PI / 2.0)).clamp(-1.0, 1.0),
        radius,
        opacity,
    })
}

fn lighten(colour: [f32; 4], by: f32) -> [f32; 4] {
    [
        colour[0] + (1.0 - colour[0]) * by,
        colour[1] + (1.0 - colour[1]) * by,
        colour[2] + (1.0 - colour[2]) * by,
        colour[3],
    ]
}

impl EditorScene {
    pub(super) fn avatar_poses(&self) -> Vec<(&PersonMark, AvatarPose)> {
        let (_, height) = self.size();
        let pixels_per_metre =
            height as f32 * 0.5 / (self.camera.field_of_view() * 0.5).tan().max(1e-3);
        let viewer = self.camera.eye();
        self.people
            .iter()
            .filter_map(|person| {
                let (eye, rotation) = person.camera?;
                Some((
                    person,
                    avatar_pose(eye, rotation, viewer, pixels_per_metre, person.opacity)?,
                ))
            })
            .collect()
    }

    pub fn sync_people(&mut self, gfx: &Gfx) -> bool {
        let poses: Vec<(PersonMark, AvatarPose)> = self
            .avatar_poses()
            .into_iter()
            .map(|(person, pose)| (person.clone(), pose))
            .collect();
        let key: Vec<(AvatarPose, [f32; 4], bool, u8)> = poses
            .iter()
            .map(|(person, pose)| (*pose, person.colour, person.lit, person.shape))
            .collect();
        if key == self.people_drawn && self.people_meshes.len() == poses.len() * PIECES {
            return false;
        }
        self.people_drawn = key;
        if poses.is_empty() {
            self.people_meshes.clear();
            return true;
        }
        let shapes = self
            .avatar_shapes
            .get_or_insert_with(|| AvatarShapes::new(gfx));
        let ball = Rc::clone(&shapes.ball);
        let bodies = shapes.bodies.clone();
        let wanted = poses.len() * PIECES;
        while self.people_meshes.len() < wanted {
            let mut mesh =
                GpuMesh::new(gfx, Rc::clone(&ball), None, [1.0; 4], [1.0, 1.0], false, 0);
            mesh.set_cast_shadow(false);
            mesh.set_haloless(true);
            mesh.set_outside_gi(true);
            self.people_meshes.push(mesh);
        }
        self.people_meshes.truncate(wanted);
        for ((person, pose), meshes) in poses.iter().zip(self.people_meshes.chunks_mut(PIECES)) {
            let puff = Puff::of(person.shape);
            let colour = lighten(person.colour, if person.lit { 0.3 } else { 0.12 });
            let alpha = pose.opacity;
            let r = pose.radius;
            let place = |offset: Vec3, scale: Vec3| {
                Mat4::from_scale_rotation_translation(
                    scale,
                    pose.rotation,
                    pose.position + pose.rotation * offset,
                )
            };
            let [body, left, right] = meshes else {
                continue;
            };
            let index = Puff::ALL.iter().position(|each| *each == puff).unwrap_or(0);
            body.set_geometry(gfx, Rc::clone(&bodies[index]));
            body.set_color([colour[0], colour[1], colour[2], alpha]);
            body.set_material(MATERIAL_GLOW, "");
            body.set_reflectance(0.0);
            body.write_model(gfx, place(Vec3::ZERO, Vec3::splat(r)));
            let lift = 0.1 + 0.1 * pose.gaze;
            for (mesh, side) in [(left, -1.0), (right, 1.0)] {
                let (x, y) = (side * 0.3, lift);
                let out = puff.face_at(x, y);
                mesh.set_color([0.0, 0.0, 0.0, alpha]);
                mesh.set_material(MATERIAL_GLOW, "");
                mesh.write_model(
                    gfx,
                    place(
                        Vec3::new(x * r, y * r, -(out + 0.01) * r),
                        Vec3::new(r * 0.24, r * 0.34, r * 0.12),
                    ),
                );
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distant_avatar_preserves_minimum_screen_size() {
        let pose = avatar_pose(
            Vec3::new(0.0, 0.0, -100.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            400.0,
            1.0,
        )
        .unwrap();
        let across = pose.radius * 2.0 * 400.0 / 100.0;
        assert!((across - 26.0).abs() < 1e-3, "{across}");
        let near = avatar_pose(
            Vec3::new(0.0, 0.0, -5.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            400.0,
            1.0,
        )
        .unwrap();
        assert_eq!(near.radius, HEAD, "near enough to show at its own size");
    }

    #[test]
    fn avatar_stays_upright_during_gaze_pitch() {
        let looking_down = Quat::from_euler(EulerRot::YXZ, 0.8, -0.6, 0.0);
        let pose = avatar_pose(
            Vec3::new(0.0, 0.0, -10.0),
            looking_down,
            Vec3::ZERO,
            400.0,
            1.0,
        )
        .unwrap();
        let (yaw, pitch, roll) = pose.rotation.to_euler(EulerRot::YXZ);
        assert!((yaw - 0.8).abs() < 1e-4, "keeps their heading: {yaw}");
        assert!(
            (pitch + 0.6 * LEAN).abs() < 1e-4,
            "leans only a little: {pitch}"
        );
        assert!(roll.abs() < 1e-4);
        assert!(pose.gaze < -0.3, "the eyes look down: {}", pose.gaze);
    }

    #[test]
    fn puff_shapes_differ_and_close() {
        assert_eq!(Puff::Round.radius(0.3), Puff::Round.radius(2.0));
        assert!(Puff::Clover.radius(PI / 4.0) > Puff::Clover.radius(0.0) + 0.2);
        assert!(Puff::Flower.radius(PI / 2.0) > Puff::Flower.radius(PI / 2.0 + PI / 5.0) + 0.2);
        assert!(Puff::Ghost.radius(-PI / 2.0) > Puff::Ghost.radius(PI / 2.0));
        assert!(Puff::Square.radius(PI / 4.0) > Puff::Round.radius(PI / 4.0));
        assert_eq!(Puff::of(7), Puff::Clover, "shapes wrap");
        for puff in Puff::ALL {
            let (vertices, indices) = puff.mesh();
            assert!(
                indices
                    .iter()
                    .all(|&index| (index as usize) < vertices.len())
            );
            let front = vertices[0].position;
            assert!(
                (front[2] + DEPTH).abs() < 1e-5,
                "{puff:?}: its face is toward -Z"
            );
            assert!(
                vertices.iter().all(|vertex| {
                    let n = Vec3::from_array(vertex.normal);
                    (n.length() - 1.0).abs() < 1e-3
                }),
                "{puff:?}: every normal is a unit"
            );
        }
    }

    #[test]
    fn avatar_fades_out_near_viewer() {
        assert!(
            avatar_pose(
                Vec3::new(0.0, 0.0, -0.3),
                Quat::IDENTITY,
                Vec3::ZERO,
                400.0,
                1.0
            )
            .is_none()
        );
        let fading = avatar_pose(
            Vec3::new(0.0, 0.0, -1.4),
            Quat::IDENTITY,
            Vec3::ZERO,
            400.0,
            1.0,
        )
        .unwrap();
        assert!((fading.opacity - 0.5).abs() < 1e-3, "{}", fading.opacity);
        let faint = avatar_pose(
            Vec3::new(0.0, 0.0, -10.0),
            Quat::IDENTITY,
            Vec3::ZERO,
            400.0,
            0.5,
        )
        .unwrap();
        assert!(
            (faint.opacity - 0.5).abs() < 1e-3,
            "an away person's opacity carries"
        );
    }
}
