use std::cell::RefCell;

use glam::{Mat4, Quat, Vec3, Vec4, Vec4Swizzles};

use crate::render::frame::passes::FrameContext;
use crate::render::gfx::Gfx;

pub const MIRROR_REFLECTANCE: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
pub struct PlanarMirror {
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub reflectance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlanarView {
    pub(crate) plane: Vec4,
    pub(crate) view_proj: Mat4,
    pub(crate) eye: Vec3,
    pub(crate) rect: Vec4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChosenMirror {
    pub(crate) plane: Vec4,
    pub(crate) rect: Vec4,
}

#[derive(Default)]
pub(crate) struct PlanarMirrors {
    pub(crate) candidates: RefCell<Vec<PlanarMirror>>,
}

pub(crate) fn reflection_matrix(plane: Vec4) -> Mat4 {
    let n = plane.truncate();
    let d = plane.w;
    Mat4::from_cols(
        Vec4::new(
            1.0 - 2.0 * n.x * n.x,
            -2.0 * n.x * n.y,
            -2.0 * n.x * n.z,
            0.0,
        ),
        Vec4::new(
            -2.0 * n.y * n.x,
            1.0 - 2.0 * n.y * n.y,
            -2.0 * n.y * n.z,
            0.0,
        ),
        Vec4::new(
            -2.0 * n.z * n.x,
            -2.0 * n.z * n.y,
            1.0 - 2.0 * n.z * n.z,
            0.0,
        ),
        Vec4::new(-2.0 * d * n.x, -2.0 * d * n.y, -2.0 * d * n.z, 1.0),
    )
}

pub(crate) fn mirrored_view(view_proj: Mat4, eye: Vec3, mirror: ChosenMirror) -> PlanarView {
    let reflect = reflection_matrix(mirror.plane);
    let margin = Vec4::new(-0.05, -0.05, 0.05, 0.05);
    let rect = (mirror.rect + margin).clamp(Vec4::splat(-1.0), Vec4::splat(1.0));
    PlanarView {
        plane: mirror.plane,
        view_proj: view_proj * reflect,
        eye: reflect.transform_point3(eye),
        rect,
    }
}

pub(crate) fn narrowed(view_proj: Mat4, rect: Vec4) -> Mat4 {
    let size = (rect.zw() - rect.xy()).max(glam::Vec2::splat(1e-4));
    let centre = (rect.zw() + rect.xy()) * 0.5;
    let zoom = Mat4::from_cols(
        Vec4::new(2.0 / size.x, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 / size.y, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(-2.0 * centre.x / size.x, -2.0 * centre.y / size.y, 0.0, 1.0),
    );
    zoom * view_proj
}

pub(crate) fn choose_mirror(
    mirrors: &[PlanarMirror],
    view_proj: Mat4,
    eye: Vec3,
    previous: Option<Vec4>,
) -> Option<ChosenMirror> {
    let mut planes: Vec<(Vec4, f32, Vec4)> = Vec::new();
    for mirror in mirrors {
        for axis in 0..3 {
            for sign in [-1.0_f32, 1.0] {
                let mut local = Vec3::ZERO;
                local[axis] = sign;
                let normal = (mirror.rotation * local).normalize_or_zero();
                let half = mirror.size * 0.5;
                let centre = mirror.position + normal * half[axis];
                let to_eye = eye - centre;
                if to_eye.dot(normal) <= 0.01 {
                    continue;
                }
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let mut tangent_u = Vec3::ZERO;
                tangent_u[u] = 1.0;
                let mut tangent_v = Vec3::ZERO;
                tangent_v[v] = 1.0;
                let tangent_u = mirror.rotation * tangent_u * half[u];
                let tangent_v = mirror.rotation * tangent_v * half[v];
                let (coverage, rect) = screen_coverage(
                    view_proj,
                    [
                        centre - tangent_u - tangent_v,
                        centre + tangent_u - tangent_v,
                        centre + tangent_u + tangent_v,
                        centre - tangent_u + tangent_v,
                    ],
                );
                let score = coverage * mirror.reflectance.min(1.0);
                if score <= 0.0 {
                    continue;
                }
                let plane = normal.extend(-normal.dot(centre));
                match planes
                    .iter_mut()
                    .find(|(known, _, _)| same_plane(*known, plane))
                {
                    Some((_, total, box_)) => {
                        *total += score;
                        *box_ = Vec4::new(
                            box_.x.min(rect.x),
                            box_.y.min(rect.y),
                            box_.z.max(rect.z),
                            box_.w.max(rect.w),
                        );
                    }
                    None => planes.push((plane, score, rect)),
                }
            }
        }
    }
    let best = planes
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, score, _)| *score > 1e-3)?;
    let kept = previous.and_then(|previous| {
        planes
            .iter()
            .copied()
            .find(|(plane, _, _)| same_plane(*plane, previous))
    });
    let (plane, _, rect) = match kept {
        Some(kept) if kept.1 >= best.1 * 0.67 => kept,
        _ => best,
    };
    Some(ChosenMirror { plane, rect })
}

fn same_plane(a: Vec4, b: Vec4) -> bool {
    a.truncate().dot(b.truncate()) > 0.999 && (a.w - b.w).abs() < 0.01
}

fn screen_coverage(view_proj: Mat4, corners: [Vec3; 4]) -> (f32, Vec4) {
    let mut low = Vec3::splat(f32::MAX).truncate();
    let mut high = Vec3::splat(f32::MIN).truncate();
    let mut in_front = 0;
    for corner in corners {
        let clip = view_proj * corner.extend(1.0);
        if clip.w <= 1e-4 {
            low = low.min(glam::Vec2::splat(-1.0));
            high = high.max(glam::Vec2::splat(1.0));
            continue;
        }
        in_front += 1;
        let ndc = clip.truncate().truncate() / clip.w;
        low = low.min(ndc);
        high = high.max(ndc);
    }
    if in_front == 0 {
        return (0.0, Vec4::ZERO);
    }
    let low = low.max(glam::Vec2::splat(-1.0));
    let high = high.min(glam::Vec2::splat(1.0));
    let extent = (high - low).max(glam::Vec2::ZERO);
    (
        extent.x * extent.y * 0.25,
        low.extend(high.x).extend(high.y),
    )
}

impl Gfx {
    pub fn set_planar_mirrors(&self, mirrors: Vec<PlanarMirror>) {
        *self.planar_mirrors.candidates.borrow_mut() = mirrors;
    }

    pub(crate) fn plan_planar_reflection(&self, view_proj: Mat4, eye: Vec3, realistic: bool) {
        let screen = &self.screen_space;
        let wanted = realistic
            && !self.secondary_view.get()
            && screen
                .frame
                .get()
                .has(crate::render::post::screen_space::SCREEN_REFLECTIONS);
        let previous = screen.reflections.planar_view.get().map(|view| view.plane);
        let chosen = wanted
            .then(|| {
                choose_mirror(
                    &self.planar_mirrors.candidates.borrow(),
                    view_proj,
                    eye,
                    previous,
                )
            })
            .flatten();
        screen
            .reflections
            .planar_view
            .set(chosen.map(|mirror| mirrored_view(view_proj, eye, mirror)));
    }

    pub(crate) fn planar_reflection_pass(&self, frame: &mut FrameContext<'_>) {
        let Some(view) = self.screen_space.reflections.planar_view.get() else {
            return;
        };
        let picture = self.screen_space.reflections.planar_picture(&self.device);
        let camera = self.frame_camera.get();
        let plane = view.plane - Vec4::new(0.0, 0.0, 0.0, 0.005);
        let mut individual = frame.draws.all_opaque.to_vec();
        let mut batched = self.planar_batched.borrow_mut();
        batched.prepare(self, &mut individual, None);
        self.reflection_probes.capturer.draw_planar(
            self,
            &mut frame.encoder,
            &picture.color_view,
            &picture.depth_view,
            view.view_proj,
            view.eye,
            plane,
            view.rect,
            &camera,
            &individual,
            &batched,
            frame.part_bundle,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_reflection_restores_original_point() {
        let plane = Vec4::new(0.0, 0.0, 1.0, 4.0);
        let reflect = reflection_matrix(plane);
        let point = Vec3::new(1.0, 2.0, 3.0);
        let mirrored = reflect.transform_point3(point);
        assert!((mirrored - Vec3::new(1.0, 2.0, -11.0)).length() < 1e-5);
        assert!((reflect.transform_point3(mirrored) - point).length() < 1e-5);
        let on_glass = Vec3::new(-2.0, 0.5, -4.0);
        assert!((reflect.transform_point3(on_glass) - on_glass).length() < 1e-5);
    }

    #[test]
    fn mirror_selection_favors_visible_front_face() {
        let view = glam::camera::rh::proj::directx::perspective(1.2, 16.0 / 9.0, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(
                Vec3::new(0.0, 1.6, 3.0),
                Vec3::new(0.0, 1.4, -4.0),
                Vec3::Y,
            );
        let eye = Vec3::new(0.0, 1.6, 3.0);
        let wall_mirror = PlanarMirror {
            position: Vec3::new(0.0, 1.5, -4.1),
            rotation: Quat::IDENTITY,
            size: Vec3::new(3.0, 2.0, 0.1),
            reflectance: 1.0,
        };
        let small = PlanarMirror {
            position: Vec3::new(2.0, 1.0, 0.0),
            rotation: Quat::IDENTITY,
            size: Vec3::new(0.2, 0.2, 0.2),
            reflectance: 1.0,
        };
        let plane = choose_mirror(&[small, wall_mirror], view, eye, None)
            .expect("a mirror")
            .plane;
        assert!((plane.truncate() - Vec3::Z).length() < 1e-5, "{plane}");
        assert!((plane.w - 4.05).abs() < 1e-4, "{plane}");
        let behind = PlanarMirror {
            position: Vec3::new(0.0, 1.5, 6.0),
            ..wall_mirror
        };
        assert!(choose_mirror(&[behind], view, eye, None).is_none());
    }
}
