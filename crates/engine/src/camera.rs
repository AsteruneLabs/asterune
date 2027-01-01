use asterune_game_core::instance::{CameraComponent, DEFAULT_VIEW_DISTANCE, VIEW_DISTANCE_RANGE};
use glam::{Mat4, Quat, Vec3};

use crate::render;

pub const FOV_Y_RADIANS: f32 = 70.0 * std::f32::consts::PI / 180.0;
const LIGHT_LOOKAHEAD: f32 = 25.0;
pub(crate) const FIELD_OF_VIEW_DEGREES: std::ops::RangeInclusive<f32> = 1.0..=120.0;
const NEAR: f32 = 0.014;
const VIEW_DISTANCE: f32 = DEFAULT_VIEW_DISTANCE;

pub struct ViewCamera {
    frame: (Vec3, Quat),
    last_eye: Vec3,
    lod_offset: Vec3,
    last_forward: Vec3,
    last_up: Vec3,
    vr_view: Option<(Vec3, Quat, Mat4)>,
    subject: Option<Vec3>,
    looks_at: Option<Vec3>,
    field_of_view: f32,
    view_distance: f32,
    near: f32,
    orthographic: Option<f32>,
    custom_projection: Option<Mat4>,
    culling_mask: u32,
}

impl ViewCamera {
    pub fn new() -> Self {
        Self {
            frame: (Vec3::ZERO, Quat::IDENTITY),
            last_eye: Vec3::ZERO,
            lod_offset: Vec3::ZERO,
            last_forward: -Vec3::Z,
            last_up: Vec3::Y,
            vr_view: None,
            subject: None,
            looks_at: None,
            field_of_view: FOV_Y_RADIANS,
            view_distance: VIEW_DISTANCE,
            near: NEAR,
            orthographic: None,
            custom_projection: None,
            culling_mask: u32::MAX,
        }
    }

    pub fn sync(
        &mut self,
        camera: Option<&CameraComponent>,
        subject: Option<Vec3>,
        looks_at: Option<Vec3>,
    ) {
        self.subject = subject.filter(|at| at.is_finite());
        self.looks_at = looks_at.filter(|at| at.is_finite());
        if let Some(camera) = camera
            && camera.position.is_finite()
            && camera.rotation.is_finite()
        {
            self.frame = (camera.position, camera.rotation.normalize());
        }
        self.field_of_view = camera
            .map(|camera| camera.field_of_view)
            .filter(|degrees| degrees.is_finite())
            .map_or(FOV_Y_RADIANS, |degrees| {
                degrees
                    .clamp(*FIELD_OF_VIEW_DEGREES.start(), *FIELD_OF_VIEW_DEGREES.end())
                    .to_radians()
            });
        self.near = camera
            .map(|camera| camera.near_clip)
            .filter(|near| near.is_finite() && *near > 0.0)
            .map_or(NEAR, |near| near.clamp(0.001, 1000.0));
        self.orthographic = camera
            .filter(|camera| camera.projection_type == 1)
            .map(|camera| camera.orthographic_size.max(0.01));
        self.custom_projection = camera
            .and_then(|camera| camera.custom_projection)
            .map(|matrix| Mat4::from_cols_array(&matrix));
        self.culling_mask = camera.map_or(u32::MAX, |camera| camera.culling_mask);
        let range = VIEW_DISTANCE_RANGE;
        self.view_distance = camera
            .map(|camera| camera.view_distance)
            .filter(|metres| metres.is_finite())
            .map_or(VIEW_DISTANCE, |metres| {
                metres.clamp(*range.start(), *range.end())
            });
        self.place();
    }

    #[cfg(openxr)]
    pub fn set_vr_view(&mut self, view: Option<(Vec3, Quat, Mat4)>) {
        self.vr_view = view;
        self.place();
    }

    #[cfg(openxr)]
    pub fn frame(&self) -> (Vec3, Quat) {
        self.frame
    }

    fn place(&mut self) {
        let (eye, forward, up) = if let Some((eye, rotation, _)) = self.vr_view {
            (eye, rotation * -Vec3::Z, rotation * Vec3::Y)
        } else {
            let (eye, rotation) = self.frame;
            (eye, rotation * -Vec3::Z, rotation * Vec3::Y)
        };
        self.last_eye = eye;
        self.last_forward = forward;
        self.last_up = up;
    }

    pub fn eye_position(&self) -> Vec3 {
        self.last_eye
    }

    pub fn lod_eye(&self) -> Vec3 {
        self.last_eye + self.lod_offset
    }

    pub fn set_lod_offset(&mut self, offset: Vec3) {
        self.lod_offset = offset;
    }

    pub fn focus_position(&self) -> Vec3 {
        self.subject
            .or(self.looks_at)
            .unwrap_or(self.last_eye + self.last_forward)
    }

    pub fn light_focus(&self, feet: Vec3) -> Vec3 {
        if self.subject.is_some() {
            feet
        } else {
            self.last_eye + self.last_forward * LIGHT_LOOKAHEAD
        }
    }

    pub fn forward(&self) -> Vec3 {
        self.last_forward
    }

    pub fn field_of_view(&self) -> f32 {
        self.field_of_view
    }

    pub fn view_distance(&self) -> f32 {
        self.view_distance
    }

    pub fn near(&self) -> f32 {
        self.near
    }

    pub fn culling_mask(&self) -> u32 {
        self.culling_mask
    }

    fn projection(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(0.1);
        if let Some(custom) = self.custom_projection {
            let reverse = Mat4::from_cols(
                glam::Vec4::X,
                glam::Vec4::Y,
                glam::Vec4::new(0.0, 0.0, -1.0, 0.0),
                glam::Vec4::new(0.0, 0.0, 1.0, 1.0),
            );
            return reverse * custom;
        }
        if let Some(size) = self.orthographic {
            let half_height = size * 0.5;
            let half_width = half_height * aspect;
            return render::orthographic_reverse_z(
                -half_width,
                half_width,
                -half_height,
                half_height,
                self.near,
                self.view_distance.max(self.near + 1.0),
            );
        }
        render::perspective_infinite_reverse_z(self.field_of_view, aspect, self.near)
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        if let Some((eye, rotation, projection)) = self.vr_view {
            return projection * Mat4::from_rotation_translation(rotation, eye).inverse();
        }
        self.projection(aspect)
            * glam::camera::rh::view::look_to_mat4(self.last_eye, self.last_forward, self.last_up)
    }

    pub fn sky_view_proj(&self, aspect: f32) -> Mat4 {
        self.projection(aspect)
            * glam::camera::rh::view::look_to_mat4(Vec3::ZERO, self.last_forward, self.last_up)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BenchCamera {
    Overview,
    Orbit {
        period: f32,
    },
    Ground {
        period: f32,
    },
    Track {
        eye: Vec3,
        target: Vec3,
        eye_velocity: Vec3,
        target_velocity: Vec3,
    },
}

impl BenchCamera {
    pub fn parse(value: &str) -> Option<Self> {
        if let Some(track) = value.trim().strip_prefix("track:") {
            return Self::parse_track(track);
        }
        let (name, period) = value.split_once(':').unwrap_or((value, ""));
        let period = period.parse().unwrap_or(20.0_f32).max(0.5);
        match name.trim().to_ascii_lowercase().as_str() {
            "overview" => Some(Self::Overview),
            "orbit" => Some(Self::Orbit { period }),
            "ground" => Some(Self::Ground { period }),
            _ => None,
        }
    }

    fn parse_track(value: &str) -> Option<Self> {
        let parts: Vec<_> = value.split(':').map(parse_vec3).collect::<Option<_>>()?;
        let [eye, target, eye_velocity, rest @ ..] = parts.as_slice() else {
            return None;
        };
        let target_velocity = match rest {
            [] => *eye_velocity,
            [velocity] => *velocity,
            _ => return None,
        };
        (eye.distance_squared(*target) > 0.0001).then_some(Self::Track {
            eye: *eye,
            target: *target,
            eye_velocity: *eye_velocity,
            target_velocity,
        })
    }

    pub fn view(self, center: Vec3, extent: Vec3, elapsed: f32) -> (Vec3, Vec3) {
        let radius = extent.length().max(1.0);
        let fit = radius / (FOV_Y_RADIANS * 0.5).sin().max(0.05) * 1.05;
        match self {
            Self::Overview => (center + Vec3::new(0.0, fit * 0.55, fit * 0.84), center),
            Self::Orbit { period } => {
                let angle = std::f32::consts::TAU * (elapsed / period).fract();
                (
                    center
                        + Vec3::new(
                            angle.sin() * fit * 0.84,
                            fit * 0.42,
                            angle.cos() * fit * 0.84,
                        ),
                    center,
                )
            }
            Self::Ground { period } => {
                let angle = std::f32::consts::TAU * (elapsed / period).fract();
                let distance = fit * 0.1;
                (
                    center
                        + Vec3::new(
                            angle.sin() * distance,
                            extent.y * 0.15,
                            angle.cos() * distance,
                        ),
                    center + Vec3::new(0.0, extent.y * 0.1, 0.0),
                )
            }
            Self::Track {
                eye,
                target,
                eye_velocity,
                target_velocity,
            } => (
                eye + eye_velocity * elapsed,
                target + target_velocity * elapsed,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodWalk {
    velocity: Vec3,
    after: f32,
}

impl LodWalk {
    pub fn parse(value: &str) -> Option<Self> {
        let (velocity, after) = value.split_once(':').unwrap_or((value, "0"));
        Some(Self {
            velocity: parse_vec3(velocity)?,
            after: after.trim().parse().ok()?,
        })
    }

    pub fn offset(self, elapsed: f32) -> Vec3 {
        self.velocity * (elapsed - self.after).max(0.0)
    }
}

fn parse_vec3(value: &str) -> Option<Vec3> {
    let values: Vec<_> = value
        .split(',')
        .map(str::trim)
        .map(str::parse::<f32>)
        .collect::<Result<_, _>>()
        .ok()?;
    (values.len() == 3 && values.iter().all(|value| value.is_finite()))
        .then(|| Vec3::new(values[0], values[1], values[2]))
}

pub fn parse_fixed_view(value: &str) -> Option<(Vec3, Vec3)> {
    let (eye, target) = value.split_once(':')?;
    let eye = parse_vec3(eye)?;
    let target = parse_vec3(target)?;
    (eye.distance_squared(target) > 0.0001).then_some((eye, target))
}

#[cfg(test)]
mod tests {
    use crate::render::sky_ray_matrix;
    use asterune_game_core::instance::CameraComponent;

    use super::*;

    fn turned(position: Vec3, yaw: f32, pitch: f32) -> ViewCamera {
        let mut camera = ViewCamera::new();
        let data = CameraComponent {
            position,
            rotation: Quat::from_euler(glam::EulerRot::YXZ, yaw, pitch, 0.0),
            ..CameraComponent::default()
        };
        camera.sync(Some(&data), None, None);
        camera
    }

    #[test]
    fn view_distance_projection_invariant() {
        let mut camera = ViewCamera::new();
        let mut data = CameraComponent::default();
        camera.sync(Some(&data), None, None);
        assert_eq!(camera.view_distance(), VIEW_DISTANCE);
        let default_view = camera.view_proj(1.0);
        data.view_distance = 150_000.0;
        camera.sync(Some(&data), None, None);
        assert_eq!(camera.view_distance(), 150_000.0);
        let far_view = camera.view_proj(1.0);
        assert_eq!(default_view, far_view);
        let ahead = camera.eye_position() + camera.forward() * 1_000_000.0;
        let depth = far_view.project_point3(ahead).z;
        assert!(depth > 0.0);
        assert!((NEAR / depth - 1_000_000.0).abs() < 1_000.0);
        data.view_distance = f32::NAN;
        camera.sync(Some(&data), None, None);
        assert_eq!(camera.view_distance(), VIEW_DISTANCE);
    }

    #[test]
    fn draw_uses_camera_transform_and_lens() {
        let mut camera = ViewCamera::new();
        let mut data = CameraComponent {
            position: Vec3::new(10.0, 20.0, 30.0),
            rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)
                * Quat::from_rotation_z(0.4),
            ..CameraComponent::default()
        };
        camera.sync(Some(&data), None, None);
        let projection = camera.view_proj(1.0);
        assert!(projection.is_finite());
        assert_eq!(camera.eye_position(), data.position);
        let expected = crate::render::perspective_infinite_reverse_z(FOV_Y_RADIANS, 1.0, NEAR)
            * Mat4::from_rotation_translation(data.rotation, data.position).inverse();
        assert!(projection.abs_diff_eq(expected, 0.0001));
        data.field_of_view = 35.0;
        camera.sync(Some(&data), None, None);
        assert!(camera.view_proj(1.0).x_axis.x.abs() > projection.x_axis.x.abs() * 1.8);
    }

    #[test]
    fn light_tracks_subject_or_faces_forward() {
        let mut camera = turned(Vec3::new(0.0, 5.0, 0.0), 0.0, 0.0);
        let feet = Vec3::new(3.0, 0.0, 3.0);
        assert_eq!(
            camera.light_focus(feet),
            Vec3::new(0.0, 5.0, -LIGHT_LOOKAHEAD)
        );
        camera.sync(
            Some(&CameraComponent {
                position: Vec3::new(0.0, 5.0, 0.0),
                ..Default::default()
            }),
            Some(feet),
            None,
        );
        assert_eq!(camera.light_focus(feet), feet);
        assert_eq!(camera.focus_position(), feet);
    }

    #[test]
    fn lod_walk_respects_start_delay() {
        let walk = LodWalk::parse("0,0,-2:3").unwrap();
        assert_eq!(walk.offset(2.0), Vec3::ZERO);
        assert_eq!(walk.offset(4.5), Vec3::new(0.0, 0.0, -3.0));
        assert_eq!(LodWalk::parse("1,2:3"), None);
    }

    #[test]
    fn bench_camera_parses_and_frames_scene() {
        assert_eq!(BenchCamera::parse("overview"), Some(BenchCamera::Overview));
        assert_eq!(
            BenchCamera::parse("orbit:8"),
            Some(BenchCamera::Orbit { period: 8.0 })
        );
        assert_eq!(BenchCamera::parse("nonsense"), None);

        let center = Vec3::new(10.0, 0.0, -5.0);
        let extent = Vec3::new(200.0, 40.0, 200.0);
        let (eye, target) = BenchCamera::Overview.view(center, extent, 0.0);
        assert_eq!(target, center);
        let distance = eye.distance(center);
        assert!(distance > extent.length());
        let half_angle = (extent.length() / distance).asin();
        assert!(half_angle < FOV_Y_RADIANS * 0.5);

        let start = BenchCamera::Orbit { period: 10.0 }.view(center, extent, 0.0);
        let looped = BenchCamera::Orbit { period: 10.0 }.view(center, extent, 10.0);
        assert!(start.0.distance(looped.0) < 0.001);
        let quarter = BenchCamera::Orbit { period: 10.0 }.view(center, extent, 2.5);
        assert!(start.0.distance(quarter.0) > 1.0);
    }

    #[test]
    fn bench_track_moves_at_velocities() {
        let anywhere = (Vec3::ZERO, Vec3::ONE);
        let track = BenchCamera::parse("track:0,1,0:0,1,-5:2,0,0").expect("a track view");
        assert_eq!(
            track.view(anywhere.0, anywhere.1, 1.5),
            (Vec3::new(3.0, 1.0, 0.0), Vec3::new(3.0, 1.0, -5.0))
        );
        let pan = BenchCamera::parse("track:0,1,0:0,1,-5:0,0,0:1,0,0").expect("a panning view");
        assert_eq!(
            pan.view(anywhere.0, anywhere.1, 2.0),
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(2.0, 1.0, -5.0))
        );
        assert_eq!(BenchCamera::parse("track:0,1,0:0,1,0:1,0,0"), None);
    }

    #[test]
    fn fixed_capture_view_parses() {
        let (eye, target) =
            parse_fixed_view("16, 7.5, 8:16, 6, 31").expect("valid fixed capture view");
        assert_eq!(
            (eye, target),
            (Vec3::new(16.0, 7.5, 8.0), Vec3::new(16.0, 6.0, 31.0))
        );
        assert!(parse_fixed_view("16,7:0,0,0").is_none());
        assert!(parse_fixed_view("0,0,0:0,0,0").is_none());
    }

    fn reconstruct_sky_ray(ndc_to_ray: [[f32; 4]; 4], ndc: glam::Vec2) -> glam::Vec3 {
        let matrix = glam::Mat4::from_cols_array_2d(&ndc_to_ray);
        render::unproject_ray(matrix, ndc).normalize()
    }

    #[test]
    fn sky_ignores_camera_translation() {
        let ndc = glam::Vec2::new(0.31, -0.17);
        let ray_at = |feet: glam::Vec3| {
            let camera = turned(feet, 0.4, -0.2);
            reconstruct_sky_ray(sky_ray_matrix(camera.sky_view_proj(16.0 / 9.0)), ndc)
        };
        let origin = ray_at(glam::Vec3::ZERO);
        for distance in [1.0_f32, 1_000.0, 10_000.0, 50_000.0, 200_000.0] {
            let moved = ray_at(glam::Vec3::new(distance, distance * 0.3, -distance * 0.7));
            let swing = (2.0 * ((moved - origin).length() * 0.5).asin()).to_degrees();
            assert!(
                swing < 0.001,
                "the sky swung {swing}° when the camera walked {distance} metres without turning"
            );
        }
    }

    #[test]
    fn sky_ray_precise_far_from_origin() {
        let aspect = 16.0 / 9.0_f32;
        for distance in [0.0_f32, 1_000.0, 10_000.0, 50_000.0, 200_000.0] {
            for (index, ndc) in [[0.0, 0.0], [0.31, -0.17], [-0.94, 0.88]]
                .iter()
                .enumerate()
            {
                let ndc = glam::Vec2::new(ndc[0], ndc[1]);
                let feet = glam::Vec3::new(distance, 30.0, distance * 0.6);
                let camera = turned(feet, 0.4 + index as f32, -0.2);
                let reconstructed =
                    reconstruct_sky_ray(sky_ray_matrix(camera.sky_view_proj(aspect)), ndc);

                let exact_matrix = camera.sky_view_proj(aspect).as_dmat4().inverse();
                let exact_near =
                    exact_matrix * glam::DVec4::new(ndc.x as f64, ndc.y as f64, 1.0, 1.0);
                let exact_far =
                    exact_matrix * glam::DVec4::new(ndc.x as f64, ndc.y as f64, 0.0, 1.0);
                let exact = (exact_far.truncate() * exact_near.w
                    - exact_near.truncate() * exact_far.w)
                    .normalize();

                let error = reconstructed
                    .as_dvec3()
                    .dot(exact)
                    .clamp(-1.0, 1.0)
                    .acos()
                    .to_degrees();
                assert!(
                    error < 0.05,
                    "at {distance} metres, pixel {ndc:?} reconstructs a ray {error}° off"
                );
            }
        }
    }

    #[test]
    fn sky_world_projection_match() {
        let aspect = 16.0 / 9.0_f32;
        for distance in [0.0_f32, 1_000.0, 10_000.0, 50_000.0, 200_000.0] {
            let feet = glam::Vec3::new(distance, 30.0, distance * 0.6);
            let camera = turned(feet, 0.4, -0.2);
            let view_proj = camera.view_proj(aspect);
            let ndc_to_ray = sky_ray_matrix(camera.sky_view_proj(aspect));

            for ndc in [
                glam::Vec2::ZERO,
                glam::Vec2::new(0.31, -0.17),
                glam::Vec2::new(-0.94, 0.88),
            ] {
                let ray = reconstruct_sky_ray(ndc_to_ray, ndc);
                let star = camera.eye_position() + ray * 1_500.0;
                let clip = view_proj * star.extend(1.0);
                let landed = clip.truncate().truncate() / clip.w;
                let drift = (landed - ndc).length();
                assert!(
                    drift < 0.0001,
                    "at {distance} metres the sky puts {ndc:?} where the world puts \
                     {landed:?} — the dome is sliding by {drift} of a half-screen"
                );
            }
        }
    }
}
