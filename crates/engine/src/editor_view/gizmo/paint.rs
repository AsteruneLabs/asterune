use glam::{Quat, Vec2, Vec3};

use super::GizmoHandle;
use super::layout::{GizmoLayout, HandleShape, Shape, world_per_pixel};
use crate::editor_view::camera::EditorCamera;
use crate::editor_view::scene::EditorAxis;
use crate::render::GizmoVertex;

type Rgba = [f32; 4];

const RIM: [f32; 3] = [0.035, 0.035, 0.045];
const RIM_ALPHA: f32 = 0.5;
const WHITE: [f32; 3] = [0.97, 0.97, 0.98];
const VIEW: [f32; 3] = [0.78, 0.80, 0.85];

const SHAFT: f32 = 2.25;
const RING: f32 = 2.25;
const HOT_GROW: f32 = 1.25;
const BYSTANDER: f32 = 0.16;

pub fn axis_color(axis: EditorAxis) -> [f32; 3] {
    match axis {
        EditorAxis::X => [0.94, 0.33, 0.35],
        EditorAxis::Y => [0.38, 0.80, 0.42],
        EditorAxis::Z => [0.36, 0.57, 0.98],
    }
}

fn rgba(color: [f32; 3], alpha: f32) -> Rgba {
    [color[0], color[1], color[2], alpha.clamp(0.0, 1.0)]
}

fn lighten(color: [f32; 3], amount: f32) -> [f32; 3] {
    color.map(|channel| channel + (1.0 - channel) * amount)
}

fn scale(color: [f32; 3], factor: f32) -> [f32; 3] {
    color.map(|channel| (channel * factor).clamp(0.0, 1.0))
}

fn clear(color: Rgba) -> Rgba {
    [color[0], color[1], color[2], 0.0]
}

pub struct Painter {
    pub vertices: Vec<GizmoVertex>,
    pixel: f32,
}

impl Painter {
    pub fn new(pixel: f32) -> Self {
        Self {
            vertices: Vec::new(),
            pixel,
        }
    }

    fn vertex(&mut self, position: Vec2, color: Rgba) {
        self.vertices.push(GizmoVertex {
            position: position.to_array(),
            color,
        });
    }

    fn triangle(&mut self, a: (Vec2, Rgba), b: (Vec2, Rgba), c: (Vec2, Rgba)) {
        self.vertex(a.0, a.1);
        self.vertex(b.0, b.1);
        self.vertex(c.0, c.1);
    }

    fn quad(&mut self, a: (Vec2, Rgba), b: (Vec2, Rgba), c: (Vec2, Rgba), d: (Vec2, Rgba)) {
        self.triangle(a, b, c);
        self.triangle(a, c, d);
    }

    pub fn fill_hard(&mut self, points: &[Vec2], color: Rgba) {
        if points.len() < 3 || color[3] <= 0.0 {
            return;
        }
        for index in 1..points.len() - 1 {
            self.triangle(
                (points[0], color),
                (points[index], color),
                (points[index + 1], color),
            );
        }
    }

    pub fn fill(&mut self, points: &[Vec2], color: Rgba, grow: f32) {
        let count = points.len();
        if count < 3 || color[3] <= 0.0 {
            return;
        }
        let centroid = points.iter().copied().sum::<Vec2>() / count as f32;
        let normal = |a: Vec2, b: Vec2| {
            let mut normal = (b - a).perp().normalize_or_zero();
            if normal.dot((a + b) * 0.5 - centroid) < 0.0 {
                normal = -normal;
            }
            normal
        };
        let outward: Vec<Vec2> = (0..count)
            .map(|index| {
                let before = normal(points[(index + count - 1) % count], points[index]);
                let after = normal(points[index], points[(index + 1) % count]);
                let mean = (before + after).normalize_or(after);
                mean / mean.dot(after).max(0.35)
            })
            .collect();
        let inner: Vec<Vec2> = (0..count)
            .map(|index| points[index] + outward[index] * (grow - 0.5 * self.pixel))
            .collect();
        let outer: Vec<Vec2> = (0..count)
            .map(|index| points[index] + outward[index] * (grow + 0.5 * self.pixel))
            .collect();
        self.fill_hard(&inner, color);
        let edge = clear(color);
        for index in 0..count {
            let next = (index + 1) % count;
            self.quad(
                (inner[index], color),
                (inner[next], color),
                (outer[next], edge),
                (outer[index], edge),
            );
        }
    }

    pub fn disc(&mut self, centre: Vec2, radius: f32, color: Rgba) {
        let sides = ((radius * 2.5) as usize).clamp(16, 64);
        let points: Vec<Vec2> = (0..sides)
            .map(|index| {
                let angle = index as f32 / sides as f32 * std::f32::consts::TAU;
                centre + Vec2::new(angle.cos(), angle.sin()) * radius
            })
            .collect();
        self.fill(&points, color, 0.0);
    }

    pub fn line(&mut self, points: &[Vec2], closed: bool, width: f32, color: Rgba) {
        let mut points: Vec<Vec2> = points.to_vec();
        points.dedup_by(|a, b| a.distance_squared(*b) < 1e-4);
        if closed && points.len() > 2 && points[0].distance_squared(points[points.len() - 1]) < 1e-4
        {
            points.pop();
        }
        let count = points.len();
        if count < 2 || color[3] <= 0.0 {
            return;
        }
        let pixel = self.pixel;
        let alpha = color[3] * (width / pixel).min(1.0);
        let color = [color[0], color[1], color[2], alpha];
        let edge = clear(color);
        let core = (width * 0.5 - 0.5 * pixel).max(0.0);
        let outer = core + pixel;
        let tangent = |a: Vec2, b: Vec2| (b - a).normalize_or_zero();
        let normals: Vec<Vec2> = (0..count)
            .map(|index| {
                let previous = if index > 0 {
                    Some(tangent(points[index - 1], points[index]))
                } else if closed {
                    Some(tangent(points[count - 1], points[0]))
                } else {
                    None
                };
                let next = if index + 1 < count {
                    Some(tangent(points[index], points[index + 1]))
                } else if closed {
                    Some(tangent(points[count - 1], points[0]))
                } else {
                    None
                };
                let along = match (previous, next) {
                    (Some(a), Some(b)) => (a + b).normalize_or(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => Vec2::X,
                };
                let normal = along.perp();
                let reference = next.or(previous).unwrap_or(Vec2::X).perp();
                normal / normal.dot(reference).abs().max(0.5)
            })
            .collect();
        let rail = |index: usize| {
            let (point, normal) = (points[index], normals[index]);
            [
                (point + normal * outer, edge),
                (point + normal * core, color),
                (point - normal * core, color),
                (point - normal * outer, edge),
            ]
        };
        let segments = if closed { count } else { count - 1 };
        for index in 0..segments {
            let a = rail(index);
            let b = rail((index + 1) % count);
            for strip in 0..3 {
                self.quad(a[strip], b[strip], b[strip + 1], a[strip + 1]);
            }
        }
        if !closed {
            for (end, step) in [
                (0, points[0] - points[1]),
                (count - 1, points[count - 1] - points[count - 2]),
            ] {
                let out = step.normalize_or_zero();
                let a = rail(end);
                let b = a.map(|(point, _)| (point + out * pixel, edge));
                for strip in 0..3 {
                    self.quad(a[strip], b[strip], b[strip + 1], a[strip + 1]);
                }
            }
        }
    }

    fn rimmed_line(&mut self, points: &[Vec2], closed: bool, width: f32, color: Rgba) {
        self.line(points, closed, width + 2.0, rgba(RIM, RIM_ALPHA * color[3]));
        self.line(points, closed, width, color);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub hovered: Option<GizmoHandle>,
    pub held: Option<GizmoHandle>,
    pub guide: Option<Guide>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guide {
    Slide {
        direction: Vec3,
    },
    Turn {
        axis: Vec3,
        from: Vec3,
        degrees: f32,
        radius: f32,
    },
}

fn handle_color(handle: GizmoHandle) -> [f32; 3] {
    match handle {
        GizmoHandle::Axis { axis, .. } | GizmoHandle::Plane(axis) => axis_color(axis),
        GizmoHandle::Screen => WHITE,
    }
}

pub fn paint_at(
    layout: &GizmoLayout,
    look: &Look,
    camera: &EditorCamera,
    pixel: f32,
) -> Vec<GizmoVertex> {
    let mut painter = Painter::new(pixel);
    if let Some(guide) = look.guide {
        paint_guide(&mut painter, layout, look, camera, guide);
    }
    let mut order: Vec<&HandleShape> = layout.handles.iter().collect();
    let rank = |shape: &HandleShape| match shape.shape {
        Shape::Ring { .. } => 0,
        Shape::Plane { .. } => 1,
        Shape::Arrow { .. } => 2,
        Shape::Disc { .. } => 3,
    };
    order.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.depth.total_cmp(&a.depth)));
    for shape in &order {
        if let Shape::Ring { .. } = shape.shape {
            paint_ring(&mut painter, shape, look, false);
        }
    }
    for shape in order {
        let held = look.held == Some(shape.handle);
        let hot = held || (look.held.is_none() && look.hovered == Some(shape.handle));
        let mut alpha = shape.alpha;
        if look.held.is_some() && !held {
            alpha *= match shape.shape {
                Shape::Plane { .. } | Shape::Disc { .. } => 0.0,
                _ => BYSTANDER,
            };
        }
        if alpha <= 0.0 {
            continue;
        }
        let base = handle_color(shape.handle);
        let color = if hot { lighten(base, 0.45) } else { base };
        match &shape.shape {
            Shape::Arrow {
                from,
                to,
                faces,
                outline,
            } => {
                let width = SHAFT + if hot { HOT_GROW } else { 0.0 };
                if let Some(from) = from {
                    painter.rimmed_line(&[*from, *to], false, width, rgba(color, alpha));
                }
                painter.fill(outline, rgba(RIM, RIM_ALPHA * alpha), 1.0);
                let mean =
                    faces.iter().map(|face| face.shade).sum::<f32>() / faces.len().max(1) as f32;
                painter.fill(outline, rgba(scale(color, mean), alpha), 0.0);
                for face in faces {
                    painter.fill_hard(&face.points, rgba(scale(color, face.shade), alpha));
                }
            }
            Shape::Plane { corners } => {
                let fill = if hot { 0.62 } else { 0.32 };
                painter.fill(corners, rgba(RIM, RIM_ALPHA * 0.6 * alpha), 1.0);
                painter.fill(corners, rgba(color, fill * alpha), 0.0);
                let mut edge = corners.to_vec();
                edge.push(corners[0]);
                painter.line(
                    &edge,
                    true,
                    if hot { 1.75 } else { 1.25 },
                    rgba(color, 0.95 * alpha),
                );
            }
            Shape::Disc { centre, radius } => {
                let radius = radius + if hot { 1.5 } else { 0.0 };
                painter.disc(*centre, radius + 1.25, rgba(RIM, RIM_ALPHA * alpha));
                painter.disc(
                    *centre,
                    radius,
                    rgba(WHITE, if hot { 1.0 } else { 0.86 } * alpha),
                );
            }
            Shape::Ring { .. } => paint_ring(&mut painter, shape, look, true),
        }
    }
    if layout.tool == super::GizmoTool::Rotate && look.held.is_none() {
        painter.disc(layout.origin, 3.25, rgba(RIM, RIM_ALPHA * 0.8));
        painter.disc(layout.origin, 2.25, rgba(WHITE, 0.8));
    }
    painter.vertices
}

fn paint_ring(painter: &mut Painter, shape: &HandleShape, look: &Look, near: bool) {
    let Shape::Ring { points, front, .. } = &shape.shape else {
        return;
    };
    let held = look.held == Some(shape.handle);
    let hot = held || (look.held.is_none() && look.hovered == Some(shape.handle));
    let mut alpha = shape.alpha;
    if look.held.is_some() && !held {
        alpha *= BYSTANDER;
    }
    let view = shape.handle == GizmoHandle::Screen;
    let base = if view {
        VIEW
    } else {
        handle_color(shape.handle)
    };
    let color = if hot { lighten(base, 0.45) } else { base };
    let width = if view { 1.5 } else { RING } + if hot { HOT_GROW } else { 0.0 };
    let view_alpha = if view && !hot { 0.6 } else { 1.0 };
    let count = points.len();
    if front.iter().all(|near| *near) {
        if near {
            painter.rimmed_line(points, true, width, rgba(color, alpha * view_alpha));
        }
        return;
    }
    let Some(start) = (0..count).find(|index| front[*index] != front[(index + count - 1) % count])
    else {
        return;
    };
    let mut run: Vec<Vec2> = vec![points[start]];
    let mut kind = front[start];
    for step in 1..=count {
        let index = (start + step) % count;
        run.push(points[index]);
        if front[index] != kind || step == count {
            if kind == near {
                if near {
                    painter.rimmed_line(&run, false, width, rgba(color, alpha));
                } else {
                    painter.line(
                        &run,
                        false,
                        (width - 1.0).max(1.0),
                        rgba(color, 0.26 * alpha),
                    );
                }
            }
            run = vec![points[index]];
            kind = front[index];
        }
    }
}

fn paint_guide(
    painter: &mut Painter,
    layout: &GizmoLayout,
    look: &Look,
    camera: &EditorCamera,
    guide: Guide,
) {
    let color = look.held.map_or(WHITE, handle_color);
    let project = |point: Vec3| camera.world_to_screen(point).map(Vec2::from_array);
    match guide {
        Guide::Slide { direction } => {
            let direction = direction.normalize_or_zero();
            if direction.length_squared() < 0.5 {
                return;
            }
            let reach = |sign: f32| {
                let mut distance = layout.world_arm * 4096.0;
                while distance > layout.world_arm * 0.5 {
                    if let Some(point) = project(layout.centre + direction * distance * sign) {
                        return Some(point);
                    }
                    distance *= 0.5;
                }
                None
            };
            if let (Some(a), Some(b)) = (reach(-1.0), reach(1.0)) {
                painter.line(&[a, b], false, 1.5, rgba(color, 0.55));
            }
        }
        Guide::Turn {
            axis,
            from,
            degrees,
            radius,
        } => {
            let axis = axis.normalize_or_zero();
            let from = (from - axis * from.dot(axis)).normalize_or_zero();
            if axis.length_squared() < 0.5 || from.length_squared() < 0.5 {
                return;
            }
            let Some(per_pixel) = world_per_pixel(camera, layout.centre) else {
                return;
            };
            let length = layout.arm * radius * per_pixel;
            let steps = ((degrees.abs() / 3.0).ceil() as usize).clamp(1, 240);
            let arc: Option<Vec<Vec2>> = (0..=steps)
                .map(|step| {
                    let angle = (degrees * step as f32 / steps as f32).to_radians();
                    project(layout.centre + Quat::from_axis_angle(axis, angle) * from * length)
                })
                .collect();
            let Some(arc) = arc else {
                return;
            };
            let origin = layout.origin;
            let fill = rgba(color, 0.2);
            for pair in arc.windows(2) {
                painter.triangle((origin, fill), (pair[0], fill), (pair[1], fill));
            }
            let edge = rgba(lighten(color, 0.3), 0.9);
            painter.line(&[origin, arc[0]], false, 1.5, edge);
            painter.line(&[origin, arc[arc.len() - 1]], false, 1.5, edge);
            if degrees.abs() > 0.5 {
                painter.line(&arc, false, 1.5, edge);
            }
        }
    }
}
