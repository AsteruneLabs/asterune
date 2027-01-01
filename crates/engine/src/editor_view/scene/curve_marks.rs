use std::collections::HashSet;

use asterune_game_core::World;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::object::Pose;
use glam::Vec3;

use super::EditorScene;
use crate::editor_view::overlay;
use crate::render::OverlayVertex;

const CURVE: [f32; 4] = [0.55, 0.85, 0.95, 0.55];
const HANDLE: [f32; 4] = [0.95, 0.75, 0.35, 0.9];
const PICK_PIXELS: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveHandle {
    pub id: InstanceId,
    pub index: usize,
    /// `point`, `in` or `out`.
    pub part: &'static str,
    pub world: Vec3,
    pub screen: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Course {
    pub points: Vec<Vec3>,
    pub width: f32,
    pub color: [f32; 3],
}

fn curves(
    world: &World,
) -> impl Iterator<
    Item = (
        InstanceId,
        Pose,
        &asterune_game_core::instance::object::Curve,
    ),
> {
    world.objects().filter_map(|(id, object)| {
        let curve = object.curve()?;
        Some((id, world.world_pose(id)?, curve))
    })
}

fn place(pose: Pose, local: Vec3) -> Vec3 {
    pose.position + pose.rotation * local
}

fn line(pose: Pose, curve: &asterune_game_core::instance::object::Curve) -> Vec<Vec3> {
    let table = curve.table();
    let spacing = (table.length() / 512.0).max(0.05);
    table
        .polyline(spacing)
        .into_iter()
        .map(|at| place(pose, at))
        .collect()
}

fn cross(at: Vec3, size: f32, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        overlay::segment(at - axis * size, at + axis * size, colour, out);
    }
}

fn course_marks(course: &Course, eye: Vec3, out: &mut Vec<OverlayVertex>) {
    const OVER: Vec3 = Vec3::new(0.0, 0.15, 0.0);
    let [r, g, b] = course.color;
    let ring = course.points.len() > 3 && course.points.first() == course.points.last();
    for at in course.points.iter().filter(|_| !ring) {
        cross(*at + OVER, eye.distance(*at) * 0.012, [r, g, b, 1.0], out);
    }
    if course.points.len() < 2 {
        return;
    }
    let curve = asterune_game_core::instance::object::Curve::through(course.points.clone());
    let middle = line(Pose::IDENTITY, &curve);
    let half = course.width * 0.5;
    let bank = |at: usize, side: f32| {
        let along = middle[(at + 1).min(middle.len() - 1)] - middle[at.saturating_sub(1)];
        let across = Vec3::new(-along.z, 0.0, along.x).normalize_or_zero();
        middle[at] + across * half * side + OVER
    };
    for at in 1..middle.len() {
        let line = (middle[at - 1] + OVER, middle[at] + OVER);
        overlay::segment(line.0, line.1, [r, g, b, 0.9], out);
        if ring {
            continue;
        }
        for side in [-1.0, 1.0] {
            overlay::segment(bank(at - 1, side), bank(at, side), [r, g, b, 0.45], out);
        }
    }
}

impl EditorScene {
    pub(super) fn curve_marks(
        &self,
        world: &World,
        selected: &HashSet<InstanceId>,
        occluded: &mut Vec<OverlayVertex>,
        unoccluded: &mut Vec<OverlayVertex>,
    ) {
        let eye = self.camera.eye();
        if let Some(course) = &self.course {
            course_marks(course, eye, unoccluded);
        }
        for (id, pose, curve) in curves(world) {
            let colour = if self.selected.first() == Some(&id) {
                self.style.primary
            } else if selected.contains(&id) {
                self.style.selected
            } else if self.hovered == Some(id) {
                self.style.hovered
            } else {
                CURVE
            };
            let chosen = colour != CURVE;
            let out = if chosen {
                &mut *unoccluded
            } else {
                &mut *occluded
            };
            for pair in line(pose, curve).windows(2) {
                overlay::segment(pair[0], pair[1], colour, out);
            }
            if !chosen {
                continue;
            }
            let bezier = curve.is_bezier();
            for point in &curve.shape().points {
                let at = place(pose, point.position);
                let size = eye.distance(at) * 0.012;
                cross(at, size, colour, unoccluded);
                if bezier {
                    for handle in [point.handle_in, point.handle_out] {
                        if handle != Vec3::ZERO {
                            let tip = place(pose, point.position + handle);
                            overlay::segment(at, tip, HANDLE, unoccluded);
                            cross(tip, size * 0.6, HANDLE, unoccluded);
                        }
                    }
                }
            }
        }
    }

    pub fn set_course(&mut self, course: Option<Course>) {
        self.course = course;
    }

    pub fn curve_handles(&self) -> Vec<CurveHandle> {
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &id in &self.selected {
            let (Some(object), Some(pose)) = (world.object(id), world.world_pose(id)) else {
                continue;
            };
            let Some(curve) = object.curve() else {
                continue;
            };
            let bezier = curve.is_bezier();
            for (index, point) in curve.shape().points.iter().enumerate() {
                let mut parts = vec![("point", point.position)];
                if bezier {
                    parts.push(("in", point.position + point.handle_in));
                    parts.push(("out", point.position + point.handle_out));
                }
                for (part, local) in parts {
                    if part != "point" && local == point.position {
                        continue;
                    }
                    let world = place(pose, local);
                    if let Some(screen) = self.camera.world_to_screen(world) {
                        out.push(CurveHandle {
                            id,
                            index,
                            part,
                            world,
                            screen,
                        });
                    }
                }
            }
        }
        out
    }

    pub(super) fn curve_at(&self, x: f32, y: f32) -> Option<InstanceId> {
        let world = self.world.as_ref()?;
        let press = glam::Vec2::new(x, y);
        let mut best: Option<(f32, InstanceId)> = None;
        for (id, pose, curve) in curves(world) {
            let screen: Vec<Option<glam::Vec2>> = line(pose, curve)
                .into_iter()
                .map(|at| self.camera.world_to_screen(at).map(glam::Vec2::from_array))
                .collect();
            for pair in screen.windows(2) {
                let (Some(a), Some(b)) = (pair[0], pair[1]) else {
                    continue;
                };
                let along = b - a;
                let t = ((press - a).dot(along) / along.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let distance = press.distance(a + along * t);
                if distance <= PICK_PIXELS && best.is_none_or(|(nearest, _)| distance < nearest) {
                    best = Some((distance, id));
                }
            }
        }
        best.map(|(_, id)| id)
    }
}
