use glam::{Mat4, Vec3};

use crate::render::effects::lights::{LightKind, LightLayers, LocalLight};

pub const MAX_LOCAL_SHADOW_CASTERS: usize = 8;

pub const MAX_PROJECTED_SHADOW_LAYERS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointShadowLight {
    pub position: Vec3,
    pub range: f32,
    pub near: f32,
    pub layers: LightLayers,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedShadowLight {
    pub view: Mat4,
    pub position: Vec3,
    pub range: f32,
    pub layers: LightLayers,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalShadowCaster {
    pub source_index: usize,
    pub light: LocalLight,
    pub score: f32,
}

pub fn select_local_shadow_casters(lights: &[LocalLight], camera: Vec3) -> Vec<LocalShadowCaster> {
    let mut casters: Vec<_> = lights
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, light)| light.shadows)
        .map(|(source_index, light)| {
            let distance = light.position.distance(camera).max(1.0);
            let color_energy = (light.color.x + light.color.y + light.color.z) / 3.0;
            let score =
                light.brightness.max(0.0) * color_energy.max(0.0) * light.range.max(0.0) / distance;
            LocalShadowCaster {
                source_index,
                light,
                score,
            }
        })
        .filter(|caster| caster.score > 0.0)
        .collect();
    casters.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut points = 0;
    let mut projected = 0;
    casters.retain(|caster| match caster.light.kind {
        LightKind::Point => {
            if points == MAX_LOCAL_SHADOW_CASTERS {
                return false;
            }
            points += 1;
            true
        }
        _ => {
            let layers = projected_shadow_views(caster.light).len();
            if layers == 0 || projected + layers > MAX_PROJECTED_SHADOW_LAYERS {
                return false;
            }
            projected += layers;
            true
        }
    });
    casters.sort_by_key(|caster| caster.source_index);
    casters
}

#[cfg(feature = "render-shadows")]
pub fn point_shadow_views(position: Vec3, range: f32, near: f32) -> [Mat4; 6] {
    let far = range.max(0.056);
    let near = near.clamp(0.014, far - 0.014);
    let mut projection =
        glam::camera::rh::proj::directx::perspective(90_f32.to_radians(), 1.0, near, far);
    projection.y_axis.y = -projection.y_axis.y;
    [
        (Vec3::X, -Vec3::Y),
        (-Vec3::X, -Vec3::Y),
        (Vec3::Y, Vec3::Z),
        (-Vec3::Y, -Vec3::Z),
        (Vec3::Z, -Vec3::Y),
        (-Vec3::Z, -Vec3::Y),
    ]
    .map(|(direction, up)| {
        projection * glam::camera::rh::view::look_at_mat4(position, position + direction, up)
    })
}

fn stable_shadow_up(direction: Vec3) -> Vec3 {
    if direction.y.abs() < 0.95 {
        Vec3::Y
    } else {
        Vec3::X
    }
}

const PROJECTED_NEAR: f32 = 0.05;
const MIN_PROJECTED_RANGE: f32 = 0.15;

pub(crate) fn projected_depth_scale(range: f32) -> f32 {
    let far = range.max(MIN_PROJECTED_RANGE);
    PROJECTED_NEAR * far / (far - PROJECTED_NEAR)
}

fn projected_shadow_matrix(
    eye: Vec3,
    direction: Vec3,
    up: Vec3,
    angle: f32,
    range: f32,
) -> Option<Mat4> {
    let direction = direction.normalize_or_zero();
    if direction.length_squared() < 0.5 {
        return None;
    }
    let up = if up.length_squared() < 0.5 || up.dot(direction).abs() > 0.98 {
        stable_shadow_up(direction)
    } else {
        up
    };
    let projection = glam::camera::rh::proj::directx::perspective(
        angle.clamp(1.0, 175.0).to_radians(),
        1.0,
        PROJECTED_NEAR,
        range.max(MIN_PROJECTED_RANGE),
    );
    Some(projection * glam::camera::rh::view::look_at_mat4(eye, eye + direction, up))
}

fn surface_shadow_origins(
    position: Vec3,
    direction: Vec3,
    axis_u: Vec3,
    axis_v: Vec3,
) -> [Vec3; 4] {
    let center = position + direction * 0.03;
    [
        center - axis_u * 0.5 - axis_v * 0.5,
        center + axis_u * 0.5 - axis_v * 0.5,
        center - axis_u * 0.5 + axis_v * 0.5,
        center + axis_u * 0.5 + axis_v * 0.5,
    ]
}

const STRIP: f32 = 8.0;

pub(crate) fn strip_source(kind: LightKind) -> Option<f32> {
    let LightKind::Area { axis_u, axis_v, .. } = kind else {
        return None;
    };
    let (u, v) = (axis_u.length(), axis_v.length());
    (u.min(v) * STRIP <= u.max(v)).then_some(u.min(v))
}

pub fn projected_shadow_views(light: LocalLight) -> Vec<Mat4> {
    match light.kind {
        LightKind::Point => Vec::new(),
        LightKind::Spot { direction, angle } => {
            let direction = direction.normalize_or_zero();
            projected_shadow_matrix(
                light.position + direction * 0.03,
                direction,
                stable_shadow_up(direction),
                angle,
                light.range,
            )
            .into_iter()
            .collect()
        }
        LightKind::Surface {
            direction,
            angle,
            axis_u,
            axis_v,
        } => {
            let direction = direction.normalize_or_zero();
            if direction.length_squared() < 0.5 {
                return Vec::new();
            }
            surface_shadow_origins(light.position, direction, axis_u, axis_v)
                .into_iter()
                .filter_map(|origin| {
                    projected_shadow_matrix(
                        origin,
                        direction,
                        axis_v.normalize_or_zero(),
                        angle,
                        light.range,
                    )
                })
                .collect()
        }
        LightKind::Area {
            direction,
            axis_u,
            axis_v,
            two_sided,
        } => {
            let direction = direction.normalize_or_zero();
            if direction.length_squared() < 0.5 {
                return Vec::new();
            }
            if two_sided {
                return Vec::new();
            }
            let origins = if strip_source(light.kind).is_some() {
                let center = light.position + direction * 0.03;
                let end = if axis_u.length_squared() > axis_v.length_squared() {
                    axis_u
                } else {
                    axis_v
                };
                vec![center - end, center + end]
            } else {
                surface_shadow_origins(light.position, direction, axis_u * 2.0, axis_v * 2.0)
                    .to_vec()
            };
            origins
                .into_iter()
                .filter_map(|origin| {
                    projected_shadow_matrix(
                        origin,
                        direction,
                        axis_v.normalize_or_zero(),
                        150.0,
                        light.range,
                    )
                })
                .collect()
        }
    }
}

#[cfg(feature = "render-shadows")]
pub fn cascade_splits(near: f32, far: f32, count: usize, lambda: f32) -> Vec<f32> {
    let count = count.clamp(1, 4);
    let near = near.max(0.001);
    let far = far.max(near + 0.001);
    (1..=count)
        .map(|i| {
            let p = i as f32 / count as f32;
            let log = near * (far / near).powf(p);
            let uniform = near + (far - near) * p;
            uniform + (log - uniform) * lambda.clamp(0.0, 1.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "render-shadows")]
    #[test]
    fn cascade_splits_increase_to_far_plane() {
        let splits = cascade_splits(0.1, 1000.0, 4, 0.7);
        assert!(splits.windows(2).all(|v| v[0] < v[1]));
        assert!((splits[3] - 1000.0).abs() < 0.01);
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn local_shadow_views_cover_receivers() {
        let position = Vec3::new(1.0, 2.0, 3.0);
        let near = 1.75;
        let range = 24.0;
        let views = point_shadow_views(position, range, near);
        assert!(views.iter().all(|matrix| matrix.is_finite()));
        let near_clip = views[0] * (position + Vec3::X * near).extend(1.0);
        let far_clip = views[0] * (position + Vec3::X * range).extend(1.0);
        assert!((near_clip.z / near_clip.w).abs() < 1e-4);
        assert!((far_clip.z / far_clip.w - 1.0).abs() < 1e-4);
        let point = LocalLight {
            kind: LightKind::Point,
            position: Vec3::ZERO,
            color: Vec3::ONE,
            brightness: 2.0,
            range: 24.0,
            shadows: true,
            ..Default::default()
        };
        assert_eq!(select_local_shadow_casters(&[point], Vec3::Z).len(), 1);

        let spot = LocalLight {
            kind: LightKind::Spot {
                direction: -Vec3::Z,
                angle: 55.0,
            },
            ..point
        };
        let spot_matrix = projected_shadow_views(spot)
            .into_iter()
            .next()
            .expect("SpotLight projection");
        let spot_center = spot_matrix * Vec3::new(0.0, 0.0, -4.0).extend(1.0);
        assert!(spot_center.x.abs() < 0.001 && spot_center.y.abs() < 0.001);

        let surface = LocalLight {
            kind: LightKind::Surface {
                direction: Vec3::X,
                angle: 90.0,
                axis_u: Vec3::Y * 4.0,
                axis_v: Vec3::Z * 2.0,
            },
            ..point
        };
        let surface_views = projected_shadow_views(surface);
        assert_eq!(surface_views.len(), 4);
        let origins =
            surface_shadow_origins(surface.position, Vec3::X, Vec3::Y * 4.0, Vec3::Z * 2.0);
        let average = origins.into_iter().sum::<Vec3>() / origins.len() as f32;
        assert!(average.abs_diff_eq(surface.position + Vec3::X * 0.03, 1e-6));
        for matrix in surface_views {
            let receiver = matrix * (surface.position + Vec3::X * 4.0).extend(1.0);
            let ndc = receiver.truncate() / receiver.w;
            assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0);
        }
    }

    #[test]
    fn shadow_pools_fill_independently_with_stable_slots() {
        let point = LocalLight {
            kind: LightKind::Point,
            position: Vec3::ZERO,
            color: Vec3::ONE,
            brightness: 1.0,
            range: 20.0,
            shadows: true,
            ..Default::default()
        };
        let mut lights = vec![point; MAX_LOCAL_SHADOW_CASTERS];
        lights.extend((0..MAX_PROJECTED_SHADOW_LAYERS).map(|i| LocalLight {
            kind: LightKind::Spot {
                direction: -Vec3::Y,
                angle: 90.0,
            },
            position: Vec3::X * i as f32,
            ..point
        }));
        let a = select_local_shadow_casters(&lights, Vec3::ZERO);
        let b = select_local_shadow_casters(&lights, Vec3::X * 100.0);
        assert_eq!(
            a.len(),
            MAX_LOCAL_SHADOW_CASTERS + MAX_PROJECTED_SHADOW_LAYERS
        );
        assert_eq!(
            a.iter().map(|s| s.source_index).collect::<Vec<_>>(),
            b.iter().map(|s| s.source_index).collect::<Vec<_>>()
        );
        for light in &mut lights[MAX_LOCAL_SHADOW_CASTERS..] {
            light.kind = LightKind::Surface {
                direction: -Vec3::Y,
                angle: 90.0,
                axis_u: Vec3::X * 2.0,
                axis_v: Vec3::Z * 2.0,
            };
        }
        let selected = select_local_shadow_casters(&lights, Vec3::ZERO);
        assert_eq!(
            selected.len(),
            MAX_LOCAL_SHADOW_CASTERS + MAX_PROJECTED_SHADOW_LAYERS / 4
        );
    }
}
