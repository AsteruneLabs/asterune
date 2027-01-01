use asterune_game_core::instance::object::{ComponentKind, Highlight};
use asterune_game_core::instance::{
    ClassId, ComponentClass, ConstraintBase, ConstraintBody, InstanceComponent, InstanceId,
};
use asterune_game_core::world::World;
use glam::{Quat, Vec3, Vec4};

use crate::render::{RIBBON_PLAIN_TEXTURE, RibbonInput, RibbonPoint};

const RING: usize = 32;

fn unlit(points: Vec<RibbonPoint>, face_camera: bool) -> RibbonInput {
    RibbonInput {
        points,
        texture: RIBBON_PLAIN_TEXTURE,
        face_camera,
        emission: 0.0,
        influence: 0.0,
        scroll: 0.0,
        z_offset: 0.0,
        on_top: false,
    }
}

fn line(points: &[Vec3], thickness: f32, color: Vec4) -> RibbonInput {
    let half = (thickness * 0.5).max(0.005);
    let ribbon = points
        .iter()
        .enumerate()
        .map(|(index, &point)| {
            let before = points[index.saturating_sub(1)];
            let after = points[(index + 1).min(points.len() - 1)];
            let tangent = (after - before).normalize_or_zero();
            RibbonPoint::new(point, half, tangent.any_orthonormal_vector(), 0.0, color)
        })
        .collect();
    unlit(ribbon, true)
}

fn quad(center: Vec3, u: Vec3, half_u: f32, v: Vec3, half_v: f32, color: Vec4) -> RibbonInput {
    unlit(
        vec![
            RibbonPoint::new(center - u * half_u, half_v, v, 0.0, color),
            RibbonPoint::new(center + u * half_u, half_v, v, 1.0, color),
        ],
        false,
    )
}

fn unit_ring() -> &'static [(f32, f32); RING + 1] {
    static RING_POINTS: std::sync::OnceLock<[(f32, f32); RING + 1]> = std::sync::OnceLock::new();
    RING_POINTS.get_or_init(|| {
        std::array::from_fn(|index| {
            let angle = index as f32 / RING as f32 * std::f32::consts::TAU;
            (angle.cos(), angle.sin())
        })
    })
}

fn ring(center: Vec3, axis_a: Vec3, axis_b: Vec3, radius: f32) -> Vec<Vec3> {
    let (a, b) = (axis_a * radius, axis_b * radius);
    unit_ring()
        .iter()
        .map(|(cos, sin)| center + a * *cos + b * *sin)
        .collect()
}

fn rgba(color: [f32; 3], transparency: f32) -> Vec4 {
    Vec3::from_array(color)
        .clamp(Vec3::ZERO, Vec3::ONE)
        .extend(1.0 - transparency.clamp(0.0, 1.0))
}

fn adornee_box(world: &World, id: InstanceId) -> Option<(Vec3, Quat, Vec3)> {
    let object = world.world_object(id)?;
    if object.geometry.is_some() || object.collider.is_some() {
        let pose = world.world_pose(id)?;
        return Some((pose.position, pose.rotation, object.size()));
    }
    let (pose, size) = world.instances().object_bounding_box(id)?;
    Some((pose.position, pose.rotation, size))
}

fn selection_box(out: &mut Vec<RibbonInput>, highlight: &Highlight, at: (Vec3, Quat, Vec3)) {
    let (position, rotation, size) = at;
    let half = size * 0.5;
    let axes = [rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z];
    if highlight.fill_transparency < 1.0 {
        let color = rgba(highlight.fill_color, highlight.fill_transparency);
        for (normal, u, v) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
            for sign in [-1.0, 1.0] {
                out.push(quad(
                    position + axes[normal] * half[normal] * sign,
                    axes[u],
                    half[u],
                    axes[v],
                    half[v],
                    color,
                ));
            }
        }
    }
    if highlight.transparency < 1.0 && highlight.line_thickness > 0.0 {
        let color = rgba(highlight.color, highlight.transparency);
        let corner = |x: f32, y: f32, z: f32| {
            position + axes[0] * half.x * x + axes[1] * half.y * y + axes[2] * half.z * z
        };
        for a in [-1.0, 1.0] {
            for b in [-1.0, 1.0] {
                for (from, to) in [
                    (corner(-1.0, a, b), corner(1.0, a, b)),
                    (corner(a, -1.0, b), corner(a, 1.0, b)),
                    (corner(a, b, -1.0), corner(a, b, 1.0)),
                ] {
                    out.push(line(&[from, to], highlight.line_thickness, color));
                }
            }
        }
    }
}

fn selection_sphere(out: &mut Vec<RibbonInput>, highlight: &Highlight, at: (Vec3, Quat, Vec3)) {
    let (position, rotation, size) = at;
    let radius = size.length() * 0.5;
    let axes = [rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z];
    if highlight.fill_transparency < 1.0 {
        let color = rgba(highlight.fill_color, highlight.fill_transparency);
        let bands = 12;
        for band in 0..bands {
            let low = (band as f32 / bands as f32 - 0.5) * std::f32::consts::PI;
            let high = ((band + 1) as f32 / bands as f32 - 0.5) * std::f32::consts::PI;
            let middle = (low + high) * 0.5;
            let height = (high.sin() - low.sin()) * radius * 0.5;
            let points = ring(
                position + axes[1] * (middle.sin() * radius),
                axes[0],
                axes[2],
                middle.cos() * radius,
            );
            let ribbon = points
                .iter()
                .enumerate()
                .map(|(index, &point)| {
                    let u = index as f32 / RING as f32;
                    let outward = (point - position).normalize_or_zero();
                    let along = (axes[1] - outward * outward.dot(axes[1])).normalize_or_zero();
                    RibbonPoint::new(point, height.abs(), along, u, color)
                })
                .collect();
            out.push(unlit(ribbon, false));
        }
    }
    if highlight.transparency < 1.0 {
        let color = rgba(highlight.color, highlight.transparency);
        let thickness = highlight.line_thickness.max(0.02);
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            out.push(line(
                &ring(position, axes[a], axes[b], radius),
                thickness,
                color,
            ));
        }
    }
}

fn rope_points(start: Vec3, end: Vec3, length: f32) -> Vec<Vec3> {
    let gap = start.distance(end);
    let slack = (length - gap).max(0.0);
    let sag = (slack * gap * 3.0 / 8.0).sqrt();
    (0..=24)
        .map(|index| {
            let t = index as f32 / 24.0;
            start.lerp(end, t) - Vec3::Y * (sag * 4.0 * t * (1.0 - t))
        })
        .collect()
}

fn spring_points(start: Vec3, end: Vec3, coils: f32, radius: f32) -> Vec<Vec3> {
    let along = end - start;
    let axis = along.normalize_or(Vec3::Y);
    let a = axis.any_orthonormal_vector();
    let b = axis.cross(a);
    let turns = coils.clamp(0.0, 64.0);
    let steps = ((turns * 16.0).ceil() as usize).clamp(2, 1000);
    (0..=steps)
        .map(|index| {
            let t = index as f32 / steps as f32;
            let angle = t * turns * std::f32::consts::TAU;
            start + along * t + (a * angle.cos() + b * angle.sin()) * radius
        })
        .collect()
}

fn attachment_world(world: &World, id: Option<InstanceId>) -> Option<(Vec3, Quat)> {
    world.world_pose(id?).map(Into::into)
}

fn constraint(
    out: &mut Vec<RibbonInput>,
    world: &World,
    base: &ConstraintBase,
    body: &ConstraintBody,
) {
    let color = rgba(base.color, 0.0);
    let start = attachment_world(world, base.attachment0);
    let end = attachment_world(world, base.attachment1);
    let ring_at = |out: &mut Vec<RibbonInput>, at: (Vec3, Quat), radius: f32| {
        let axis = at.1 * Vec3::X;
        let a = axis.any_orthonormal_vector();
        out.push(line(
            &ring(at.0, a, axis.cross(a), radius),
            radius * 0.25,
            color,
        ));
    };
    match (body, start, end) {
        (
            ConstraintBody::Rope {
                length, thickness, ..
            },
            Some(start),
            Some(end),
        ) => {
            out.push(line(
                &rope_points(start.0, end.0, *length),
                *thickness,
                color,
            ));
        }
        (ConstraintBody::Rod { thickness, .. }, Some(start), Some(end)) => {
            out.push(line(&[start.0, end.0], *thickness, color));
        }
        (
            ConstraintBody::Spring {
                coils,
                radius,
                thickness,
                ..
            },
            Some(start),
            Some(end),
        ) => out.push(line(
            &spring_points(start.0, end.0, *coils, *radius),
            *thickness,
            color,
        )),
        (ConstraintBody::TorsionSpring { coils, radius, .. }, Some(start), Some(_)) => {
            let axis = start.1 * Vec3::X;
            let tip = start.0 + axis * radius.max(0.05) * 2.0;
            out.push(line(
                &spring_points(start.0, tip, *coils, *radius),
                radius * 0.25,
                color,
            ));
        }
        (
            ConstraintBody::BallSocket { radius, .. }
            | ConstraintBody::Hinge { radius, .. }
            | ConstraintBody::Universal { radius, .. },
            Some(start),
            end,
        ) => {
            ring_at(out, start, *radius);
            if let Some(end) = end {
                ring_at(out, end, *radius);
                out.push(line(&[start.0, end.0], radius * 0.25, color));
            }
        }
        (
            ConstraintBody::Prismatic { size, .. } | ConstraintBody::Cylindrical { size, .. },
            Some(start),
            Some(end),
        ) => out.push(line(&[start.0, end.0], size * 0.1, color)),
        (_, Some(start), Some(end)) => out.push(line(&[start.0, end.0], 0.05, color)),
        (_, Some(start), None) => ring_at(out, start, 0.2),
        _ => {}
    }
}

pub(crate) fn gizmo_ribbons(world: &World) -> Vec<RibbonInput> {
    let mut out = Vec::new();
    let instances = world.instances();
    let in_place = |id: InstanceId| {
        instances.is_descendant_of(id, world.world_root_id())
            || world
                .data_model
                .get_service(ClassId::Players)
                .is_some_and(|players| instances.is_descendant_of(id, players))
    };
    for &id in instances.builtin_ids(ComponentKind::Highlight).iter() {
        let Some(highlight) = world
            .object(id)
            .and_then(|object| object.highlight())
            .filter(|highlight| highlight.enabled && in_place(id))
        else {
            continue;
        };
        let Some(at) = adornee_box(world, id) else {
            continue;
        };
        let first = out.len();
        if highlight.shape == 1 {
            selection_sphere(&mut out, highlight, at);
        } else {
            selection_box(&mut out, highlight, at);
        }
        if highlight.always_on_top {
            for ribbon in &mut out[first..] {
                ribbon.on_top = true;
            }
        }
    }
    for &id in instances
        .component_ids(ComponentClass::PhysicsBinding)
        .iter()
    {
        let Some(node) = instances.get(id) else {
            continue;
        };
        if let InstanceComponent::Constraint(value) = &node.component
            && value.base.visible
            && in_place(id)
        {
            constraint(&mut out, world, &value.base, &value.body);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_sags_only_with_slack() {
        let start = Vec3::new(-2.0, 5.0, 0.0);
        let end = Vec3::new(2.0, 5.0, 0.0);
        let taut = rope_points(start, end, 4.0);
        assert!(taut.iter().all(|point| (point.y - 5.0).abs() < 1e-4));
        let slack = rope_points(start, end, 8.0);
        assert!(slack[12].y < 4.0, "the middle hangs: {:?}", slack[12]);
        assert_eq!(slack.first(), Some(&start));
        assert_eq!(slack.last(), Some(&end));
    }

    #[test]
    fn spring_coils_follow_axis() {
        let points = spring_points(Vec3::ZERO, Vec3::new(0.0, 4.0, 0.0), 3.0, 0.5);
        for point in &points {
            let off_axis = Vec3::new(point.x, 0.0, point.z).length();
            assert!((off_axis - 0.5).abs() < 1e-3, "{point:?}");
        }
        assert!((points.last().unwrap().y - 4.0).abs() < 1e-4);
    }

    #[test]
    fn selection_box_draws_edges_and_optional_fill() {
        let mut highlight = Highlight::default();
        let mut out = Vec::new();
        selection_box(
            &mut out,
            &highlight,
            (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE),
        );
        assert_eq!(out.len(), 12, "edges only: the surface is transparent");
        highlight.fill_transparency = 0.5;
        out.clear();
        selection_box(
            &mut out,
            &highlight,
            (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE),
        );
        assert_eq!(out.len(), 18);
        highlight.transparency = 1.0;
        out.clear();
        selection_box(
            &mut out,
            &highlight,
            (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE),
        );
        assert_eq!(out.len(), 6, "invisible edges are not drawn");
    }

    #[test]
    fn highlight_through_walls_is_drawn_on_top() {
        use asterune_game_core::instance::object::BuiltinComponent;
        let mut world = World::new();
        let root = world.world_root_id();
        let block = asterune_game_core::instance::object::Recipe::Block.object();
        let id = world.instances_mut().allocate(
            ClassId::Object,
            "Block",
            asterune_game_core::instance::InstanceComponent::Object(block),
        );
        world.instances_mut().set_parent(id, Some(root)).unwrap();
        let mut highlight = Highlight::default();
        world
            .instances_mut()
            .add_builtin(id, BuiltinComponent::Highlight(highlight.clone()))
            .unwrap();
        let ribbons = gizmo_ribbons(&world);
        assert!(!ribbons.is_empty() && ribbons.iter().all(|ribbon| !ribbon.on_top));
        highlight.always_on_top = true;
        world
            .instances_mut()
            .remove_builtin(id, ComponentKind::Highlight)
            .unwrap();
        world
            .instances_mut()
            .add_builtin(id, BuiltinComponent::Highlight(highlight))
            .unwrap();
        let ribbons = gizmo_ribbons(&world);
        assert!(!ribbons.is_empty() && ribbons.iter().all(|ribbon| ribbon.on_top));
    }
}
