use asterune_game_core::World;
use asterune_game_core::instance::InstanceId;
use glam::{Quat, Vec3};

use crate::editor_view::overlay;
use crate::render::OverlayVertex;

const FRUSTUM_DEPTH: f32 = 3.0;
const RAIL_SEGMENTS: usize = 16;

fn faint(colour: [f32; 4], share: f32) -> [f32; 4] {
    [colour[0], colour[1], colour[2], colour[3] * share]
}

pub(super) fn has_rig_marks(world: &World, id: InstanceId) -> bool {
    world.object(id).is_some_and(|object| {
        object.camera_rig().is_some()
            || object.impulse_source().is_some()
            || object.target_group().is_some()
    })
}

pub(super) fn rig_marks(
    world: &World,
    id: InstanceId,
    colour: [f32; 4],
    aspect: f32,
    out: &mut Vec<OverlayVertex>,
) {
    let Some(object) = world.object(id) else {
        return;
    };
    let target_at = |target: Option<InstanceId>| {
        target
            .and_then(|target| world.world_pose(target))
            .map(|pose| pose.position)
    };
    if let Some(source) = object.impulse_source()
        && source.radius > 0.0
        && let Some(pose) = world.world_pose(id)
    {
        sphere(pose.position, source.radius, faint(colour, 0.6), out);
    }
    if object.target_group().is_some()
        && let Some((centre, radius)) = world.target_group_bounds(id)
    {
        sphere(centre, radius.max(0.1), faint(colour, 0.6), out);
    }
    if object.camera_rig().is_none() {
        return;
    }
    if let Some((curve, points)) = world.dolly_rail(id, RAIL_SEGMENTS) {
        rail(&curve, &points, colour, out);
    }
    if let Some(confiner) = object.confiner()
        && let Some(bounds) = confiner.bounds
        && let Some((frame, size)) = world.object_box(bounds)
    {
        overlay::box_edges(
            frame.position,
            frame.rotation,
            size,
            faint(colour, 0.7),
            out,
        );
        let inner = (size - Vec3::splat(confiner.padding * 2.0)).max(Vec3::ZERO);
        if confiner.padding > 0.0 {
            overlay::box_edges(
                frame.position,
                frame.rotation,
                inner,
                faint(colour, 0.35),
                out,
            );
        }
    }
    let Some(shot) = world.preview_rig_shot(id) else {
        return;
    };
    frustum(
        shot.position,
        shot.rotation,
        shot.field_of_view,
        aspect,
        colour,
        out,
    );
    if let Some(follow) = object.follow()
        && let Some(at) = target_at(follow.target)
    {
        overlay::segment(at, shot.position, faint(colour, 0.6), out);
        cross(at, 0.25, colour, out);
    } else if let Some(orbit) = object.orbit()
        && let Some(at) = target_at(orbit.target)
    {
        let pivot = at + Vec3::Y * orbit.height;
        let level = Vec3::new(pivot.x, shot.position.y, pivot.z);
        let radius = Vec3::new(shot.position.x - pivot.x, 0.0, shot.position.z - pivot.z).length();
        if radius > 1e-3 {
            overlay::ring(
                level,
                (Vec3::X, Vec3::Z),
                radius,
                faint(colour, 0.45),
                true,
                out,
            );
        }
        overlay::segment(pivot, shot.position, faint(colour, 0.6), out);
        cross(pivot, 0.25, colour, out);
    } else if let Some(third) = object.third_person()
        && let Some(pose) = third.target.and_then(|target| world.world_pose(target))
    {
        let turn = Quat::from_rotation_y(yaw_of(shot.rotation));
        let shoulder = pose.position + turn * third.shoulder_offset;
        overlay::segment(pose.position, shoulder, faint(colour, 0.6), out);
        overlay::segment(shoulder, shot.position, faint(colour, 0.6), out);
        cross(shoulder, 0.2, colour, out);
    }
    let look = object
        .look_at()
        .map(|look| (look.target, look.offset))
        .or_else(|| {
            object
                .composer()
                .map(|composer| (composer.target, composer.offset))
        });
    if let Some((target, offset)) = look
        && let Some(at) = target_at(target)
    {
        overlay::segment(shot.position, at + offset, faint(colour, 0.35), out);
    }
    if let Some(composer) = object.composer() {
        let zone = |width: f32, height: f32, share: f32, out: &mut Vec<OverlayVertex>| {
            screen_rect(
                shot.position,
                shot.rotation,
                shot.field_of_view,
                aspect,
                (composer.screen_x, composer.screen_y),
                (width, height),
                faint(colour, share),
                out,
            )
        };
        zone(
            composer.dead_zone_width,
            composer.dead_zone_height,
            0.9,
            out,
        );
        zone(
            composer.soft_zone_width,
            composer.soft_zone_height,
            0.45,
            out,
        );
    }
}

fn yaw_of(rotation: Quat) -> f32 {
    let forward = rotation * -Vec3::Z;
    (-forward.x).atan2(-forward.z)
}

fn half_extent(field_of_view: f32, aspect: f32) -> (f32, f32) {
    let half_height = FRUSTUM_DEPTH * (field_of_view.clamp(1.0, 120.0).to_radians() * 0.5).tan();
    (half_height * aspect.max(0.1), half_height)
}

fn frustum(
    eye: Vec3,
    rotation: Quat,
    field_of_view: f32,
    aspect: f32,
    colour: [f32; 4],
    out: &mut Vec<OverlayVertex>,
) {
    let (half_width, half_height) = half_extent(field_of_view, aspect);
    let at = |x: f32, y: f32| eye + rotation * Vec3::new(x, y, -FRUSTUM_DEPTH);
    let corners = [
        at(-half_width, -half_height),
        at(half_width, -half_height),
        at(half_width, half_height),
        at(-half_width, half_height),
    ];
    for (index, corner) in corners.iter().enumerate() {
        overlay::segment(eye, *corner, colour, out);
        overlay::segment(*corner, corners[(index + 1) % 4], colour, out);
    }
    let notch = half_height * 0.25;
    let top = at(0.0, half_height + notch);
    overlay::segment(at(-notch, half_height), top, colour, out);
    overlay::segment(top, at(notch, half_height), colour, out);
}

#[allow(clippy::too_many_arguments)]
fn screen_rect(
    eye: Vec3,
    rotation: Quat,
    field_of_view: f32,
    aspect: f32,
    centre: (f32, f32),
    size: (f32, f32),
    colour: [f32; 4],
    out: &mut Vec<OverlayVertex>,
) {
    let (half_width, half_height) = half_extent(field_of_view, aspect);
    let x = (centre.0 - 0.5) * 2.0 * half_width;
    let y = (0.5 - centre.1) * 2.0 * half_height;
    let (w, h) = (
        size.0.clamp(0.0, 2.0) * half_width,
        size.1.clamp(0.0, 2.0) * half_height,
    );
    let at = |dx: f32, dy: f32| eye + rotation * Vec3::new(x + dx, y + dy, -FRUSTUM_DEPTH);
    let corners = [at(-w, -h), at(w, -h), at(w, h), at(-w, h)];
    for (index, corner) in corners.iter().enumerate() {
        overlay::segment(*corner, corners[(index + 1) % 4], colour, out);
    }
}

fn rail(curve: &[Vec3], points: &[Vec3], colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    for pair in curve.windows(2) {
        overlay::segment(pair[0], pair[1], faint(colour, 0.8), out);
    }
    for point in points {
        cross(*point, 0.2, colour, out);
    }
}

fn cross(at: Vec3, size: f32, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        overlay::segment(at - axis * size, at + axis * size, colour, out);
    }
}

fn sphere(centre: Vec3, radius: f32, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    for plane in [(Vec3::X, Vec3::Z), (Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z)] {
        overlay::ring(centre, plane, radius, colour, true, out);
    }
}
