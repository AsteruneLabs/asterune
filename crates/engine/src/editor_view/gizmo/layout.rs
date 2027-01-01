use glam::{Quat, Vec2, Vec3};

use super::{EditorTransform, GizmoHandle, GizmoTool, directions, rotation_axis};
use crate::editor_view::camera::EditorCamera;

const ARM_GAP: f32 = 11.0;
const CONE_LENGTH: f32 = 19.0;
const CONE_RADIUS: f32 = 6.75;
const CUBE_HALF: f32 = 6.0;
const CENTRE_RADIUS: f32 = 6.5;
const PLANE_NEAR: f32 = 0.3;
const PLANE_FAR: f32 = 0.56;
pub const VIEW_RING: f32 = 1.22;
const RING_SEGMENTS: usize = 72;
const VIEW_RING_SEGMENTS: usize = 96;
const REACH: f32 = 7.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub points: Vec<Vec2>,
    pub shade: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Arrow {
        from: Option<Vec2>,
        to: Vec2,
        faces: Vec<Face>,
        outline: Vec<Vec2>,
    },
    Plane {
        corners: [Vec2; 4],
    },
    Ring {
        points: Vec<Vec2>,
        front: Vec<bool>,
        axis: Vec3,
        basis: (Vec3, Vec3),
    },
    Disc {
        centre: Vec2,
        radius: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct HandleShape {
    pub handle: GizmoHandle,
    pub alpha: f32,
    pub depth: f32,
    pub anchor: Vec2,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GizmoLayout {
    pub tool: GizmoTool,
    pub origin: Vec2,
    pub arm: f32,
    pub handles: Vec<HandleShape>,
    pub centre: Vec3,
    pub world_arm: f32,
}

pub(crate) fn to_eye(camera: &EditorCamera, point: Vec3) -> Vec3 {
    let (_, _, forward) = camera.basis();
    if camera.orthographic() {
        -forward
    } else {
        (camera.eye() - point).normalize_or(-forward)
    }
}

fn project(camera: &EditorCamera, point: Vec3) -> Option<Vec2> {
    camera.world_to_screen(point).map(Vec2::from_array)
}

pub(crate) fn world_per_pixel(camera: &EditorCamera, point: Vec3) -> Option<f32> {
    let (right, _, _) = camera.basis();
    let origin = project(camera, point)?;
    let stepped = project(camera, point + right)?;
    let pixels = origin.distance(stepped);
    (pixels > 1e-4).then_some(1.0 / pixels)
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn light(camera: &EditorCamera) -> Vec3 {
    let (right, up, forward) = camera.basis();
    (up * 0.75 - forward * 0.55 - right * 0.3).normalize()
}

fn shade(normal: Vec3, light: Vec3) -> f32 {
    0.66 + 0.46 * normal.dot(light).max(0.0)
}

pub(crate) fn hull(points: &[Vec2]) -> Vec<Vec2> {
    let mut sorted: Vec<Vec2> = points.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    sorted.dedup_by(|a, b| a.distance_squared(*b) < 1e-6);
    if sorted.len() < 3 {
        return sorted;
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut lower: Vec<Vec2> = Vec::new();
    for &point in &sorted {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], point) <= 0.0
        {
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<Vec2> = Vec::new();
    for &point in sorted.iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], point) <= 0.0
        {
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn cone(
    camera: &EditorCamera,
    apex: Vec3,
    base: Vec3,
    radius: f32,
    light: Vec3,
) -> Option<(Vec<Face>, Vec<Vec2>)> {
    const SIDES: usize = 20;
    let axis = (apex - base).normalize_or_zero();
    let (u, v) = axis.any_orthonormal_pair();
    let rim: Vec<Vec3> = (0..SIDES)
        .map(|index| {
            let angle = index as f32 / SIDES as f32 * std::f32::consts::TAU;
            base + (u * angle.cos() + v * angle.sin()) * radius
        })
        .collect();
    let apex_screen = project(camera, apex)?;
    let rim_screen: Vec<Vec2> = rim
        .iter()
        .map(|point| project(camera, *point))
        .collect::<Option<_>>()?;
    let mut faces = Vec::new();
    let cap = -axis;
    if cap.dot(to_eye(camera, base)) > 0.0 {
        faces.push(Face {
            points: rim_screen.clone(),
            shade: shade(cap, light) * 0.8,
        });
    }
    for index in 0..SIDES {
        let next = (index + 1) % SIDES;
        let (a, b) = (rim[index], rim[next]);
        let middle = (apex + a + b) / 3.0;
        let mut normal = (a - apex).cross(b - apex).normalize_or_zero();
        let outward = middle - (base + axis * (middle - base).dot(axis));
        if normal.dot(outward) < 0.0 {
            normal = -normal;
        }
        if normal.dot(to_eye(camera, middle)) <= 0.0 {
            continue;
        }
        faces.push(Face {
            points: vec![apex_screen, rim_screen[index], rim_screen[next]],
            shade: shade(normal, light),
        });
    }
    let mut outline_points = rim_screen;
    outline_points.push(apex_screen);
    Some((faces, hull(&outline_points)))
}

fn cube(
    camera: &EditorCamera,
    centre: Vec3,
    axes: [Vec3; 3],
    half: f32,
    light: Vec3,
) -> Option<(Vec<Face>, Vec<Vec2>)> {
    let corner = |x: f32, y: f32, z: f32| centre + (axes[0] * x + axes[1] * y + axes[2] * z) * half;
    let mut faces = Vec::new();
    let mut corners = Vec::new();
    for (normal_axis, a, b) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
        for sign in [-1.0f32, 1.0] {
            let normal = axes[normal_axis] * sign;
            let middle = centre + normal * half;
            let mut square = Vec::with_capacity(4);
            for (s, t) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut at = [0.0f32; 3];
                at[normal_axis] = sign;
                at[a] = s;
                at[b] = t;
                square.push(project(camera, corner(at[0], at[1], at[2]))?);
            }
            corners.extend_from_slice(&square);
            if normal.dot(to_eye(camera, middle)) > 0.0 {
                faces.push(Face {
                    points: square,
                    shade: shade(normal, light),
                });
            }
        }
    }
    Some((faces, hull(&corners)))
}

pub fn arm_for(camera: &EditorCamera, centre: Vec3, radius: f32) -> f32 {
    const SHORTEST: f32 = 84.0;
    const LONGEST: f32 = 150.0;
    let Some(per_pixel) = world_per_pixel(camera, centre) else {
        return SHORTEST;
    };
    (radius / per_pixel + 24.0).clamp(SHORTEST, LONGEST)
}

pub fn layout(
    camera: &EditorCamera,
    tool: GizmoTool,
    transform: EditorTransform,
    centre: Vec3,
    local_axes: bool,
    arm: f32,
) -> Option<GizmoLayout> {
    let local_axes = tool.local_axes(local_axes);
    let origin = project(camera, centre)?;
    let per_pixel = world_per_pixel(camera, centre)?;
    let world_arm = arm * per_pixel;
    let (right, up, forward) = camera.basis();
    let screen = (right, up);
    let eye_dir = to_eye(camera, centre);
    let light = light(camera);
    let depth_of = |point: Vec3| (point - camera.eye()).dot(forward);
    let rotation: Quat = if local_axes {
        transform.quat()
    } else {
        Quat::IDENTITY
    };
    let axes = [rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z];
    let mut handles = Vec::new();
    for &handle in tool.handles() {
        match (tool, handle) {
            (GizmoTool::Rotate, GizmoHandle::Screen) => {
                let radius = arm * VIEW_RING;
                let points: Vec<Vec2> = (0..VIEW_RING_SEGMENTS)
                    .map(|index| {
                        let angle =
                            index as f32 / VIEW_RING_SEGMENTS as f32 * std::f32::consts::TAU;
                        origin + Vec2::new(angle.cos(), -angle.sin()) * radius
                    })
                    .collect();
                handles.push(HandleShape {
                    handle,
                    alpha: 1.0,
                    depth: depth_of(centre),
                    anchor: origin + Vec2::new(0.0, -radius),
                    shape: Shape::Ring {
                        front: vec![true; points.len()],
                        points,
                        axis: eye_dir,
                        basis: (right, up),
                    },
                });
            }
            (GizmoTool::Rotate, _) => {
                let axis = rotation_axis(handle, transform, local_axes, right.cross(up));
                let (u, v) = axis.any_orthonormal_pair();
                let facing = axis.dot(eye_dir).abs();
                let mut points = Vec::with_capacity(RING_SEGMENTS);
                let mut front = Vec::with_capacity(RING_SEGMENTS);
                for index in 0..RING_SEGMENTS {
                    let angle = index as f32 / RING_SEGMENTS as f32 * std::f32::consts::TAU;
                    let direction = u * angle.cos() + v * angle.sin();
                    points.push(project(camera, centre + direction * world_arm)?);
                    front.push(facing > 0.92 || direction.dot(eye_dir) > -0.02);
                }
                let anchor = nearest_front_middle(&points, &front).unwrap_or(points[0]);
                handles.push(HandleShape {
                    handle,
                    alpha: 1.0,
                    depth: depth_of(centre),
                    anchor,
                    shape: Shape::Ring {
                        points,
                        front,
                        axis,
                        basis: (u, v),
                    },
                });
            }
            (_, GizmoHandle::Screen) => handles.push(HandleShape {
                handle,
                alpha: 1.0,
                depth: depth_of(centre) - world_arm,
                anchor: origin,
                shape: Shape::Disc {
                    centre: origin,
                    radius: CENTRE_RADIUS,
                },
            }),
            (_, GizmoHandle::Plane(normal)) => {
                let (first, second) = directions(handle, transform, local_axes, screen);
                let second = second.unwrap_or(Vec3::ZERO);
                let mut u = first;
                let mut v = second;
                if tool == GizmoTool::Move {
                    if u.dot(eye_dir) < -0.05 {
                        u = -u;
                    }
                    if v.dot(eye_dir) < -0.05 {
                        v = -v;
                    }
                }
                let facing = axes[normal.index()].dot(eye_dir).abs();
                let alpha = smoothstep(0.16, 0.36, facing);
                if alpha <= 0.01 {
                    continue;
                }
                let at = |a: f32, b: f32| centre + (u * a + v * b) * world_arm;
                let corners = [
                    project(camera, at(PLANE_NEAR, PLANE_NEAR))?,
                    project(camera, at(PLANE_FAR, PLANE_NEAR))?,
                    project(camera, at(PLANE_FAR, PLANE_FAR))?,
                    project(camera, at(PLANE_NEAR, PLANE_FAR))?,
                ];
                let middle = at(
                    (PLANE_NEAR + PLANE_FAR) * 0.5,
                    (PLANE_NEAR + PLANE_FAR) * 0.5,
                );
                handles.push(HandleShape {
                    handle,
                    alpha,
                    depth: depth_of(middle),
                    anchor: project(camera, middle)?,
                    shape: Shape::Plane { corners },
                });
            }
            (_, GizmoHandle::Axis { .. }) => {
                let (direction, _) = directions(handle, transform, local_axes, screen);
                let side = (1.0 - direction.dot(eye_dir).powi(2)).max(0.0).sqrt();
                let alpha = smoothstep(0.2, 0.42, side);
                if alpha <= 0.01 {
                    continue;
                }
                let tip = centre + direction * world_arm;
                let (faces, outline, neck) = if tool == GizmoTool::Scale {
                    let half = CUBE_HALF * per_pixel;
                    let middle = tip - direction * half;
                    let (faces, outline) = cube(camera, middle, axes, half, light)?;
                    (faces, outline, middle - direction * half)
                } else {
                    let base = tip - direction * CONE_LENGTH * per_pixel;
                    let (faces, outline) = cone(camera, tip, base, CONE_RADIUS * per_pixel, light)?;
                    (faces, outline, base + direction * per_pixel)
                };
                let to = project(camera, neck)?;
                let reach = to - origin;
                let from =
                    (reach.length() > ARM_GAP + 2.0).then(|| origin + reach.normalize() * ARM_GAP);
                handles.push(HandleShape {
                    handle,
                    alpha,
                    depth: depth_of(tip),
                    anchor: project(camera, tip)?,
                    shape: Shape::Arrow {
                        from,
                        to,
                        faces,
                        outline,
                    },
                });
            }
        }
    }
    Some(GizmoLayout {
        tool,
        origin,
        arm,
        handles,
        centre,
        world_arm,
    })
}

fn nearest_front_middle(points: &[Vec2], front: &[bool]) -> Option<Vec2> {
    let count = points.len();
    let start = (0..count).find(|index| front[*index] && !front[(index + count - 1) % count]);
    let Some(start) = start else {
        return front
            .first()
            .copied()
            .filter(|near| *near)
            .map(|_| points[0]);
    };
    let length = (0..count)
        .take_while(|step| front[(start + step) % count])
        .count();
    Some(points[(start + length / 2) % count])
}

fn segment_distance(point: Vec2, a: Vec2, b: Vec2) -> f32 {
    let along = b - a;
    let length = along.length_squared();
    if length < 1e-6 {
        return point.distance(a);
    }
    let t = ((point - a).dot(along) / length).clamp(0.0, 1.0);
    point.distance(a + along * t)
}

fn polygon_distance(point: Vec2, polygon: &[Vec2]) -> f32 {
    if polygon.len() < 3 {
        return polygon
            .iter()
            .map(|corner| point.distance(*corner))
            .fold(f32::INFINITY, f32::min);
    }
    let mut inside_positive = true;
    let mut inside_negative = true;
    let mut nearest = f32::INFINITY;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[(index + 1) % polygon.len()];
        let side = (b - a).perp_dot(point - a);
        inside_positive &= side >= 0.0;
        inside_negative &= side <= 0.0;
        nearest = nearest.min(segment_distance(point, a, b));
    }
    if inside_positive || inside_negative {
        0.0
    } else {
        nearest
    }
}

impl HandleShape {
    fn reach(&self, point: Vec2) -> Option<f32> {
        if self.alpha < 0.35 {
            return None;
        }
        let (distance, favour) = match &self.shape {
            Shape::Disc { centre, radius } => ((point.distance(*centre) - radius).max(0.0), 4.0),
            Shape::Plane { corners } => (polygon_distance(point, corners), 1.5),
            Shape::Arrow {
                from, to, outline, ..
            } => {
                let shaft = from.map_or(f32::INFINITY, |from| {
                    (segment_distance(point, from, *to) - 1.5).max(0.0)
                });
                (shaft.min(polygon_distance(point, outline)), 0.0)
            }
            Shape::Ring { points, front, .. } => {
                let count = points.len();
                let mut nearest = f32::INFINITY;
                for index in 0..count {
                    let next = (index + 1) % count;
                    let near = front[index] && front[next];
                    let distance = segment_distance(point, points[index], points[next])
                        + if near { 0.0 } else { 3.0 };
                    nearest = nearest.min(distance);
                }
                (nearest, 0.0)
            }
        };
        (distance <= REACH).then_some(distance - favour)
    }
}

impl GizmoLayout {
    pub fn pick(&self, point: Vec2) -> Option<GizmoHandle> {
        self.handles
            .iter()
            .filter_map(|shape| Some((shape.reach(point)?, shape.depth, shape.handle)))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
            .map(|(_, _, handle)| handle)
    }
}
