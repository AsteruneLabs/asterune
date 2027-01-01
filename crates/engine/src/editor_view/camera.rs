use glam::{Mat4, Vec3};

use crate::render;

pub(crate) const EDITOR_FOV_Y: f32 = 50.0_f32.to_radians();
pub(crate) const MIN_CAMERA_DISTANCE: f32 = 0.01;
pub(crate) const MAX_CAMERA_DISTANCE: f32 = 14_000.0;
pub(crate) const EDITOR_VIEW_DISTANCE: f32 = 28_000.0;

const MAX_PITCH: f32 = 1.5533;
const LAND_PITCH: f32 = 0.66;

const TURN_PER_PIXEL: f32 = 0.008;

const FLY_RESPONSE: f32 = 16.0;

const GLIDE_TIME: f32 = 0.4;

const FLY_REST: f32 = 0.0056;

const SPEED_STEP: f32 = 1.25;
const MIN_FLY_SPEED: f32 = 0.125;
const MAX_FLY_SPEED: f32 = 1000.0;
pub(crate) const DEFAULT_FLY_SPEED: f32 = 6.0;

const BOOST: f32 = 5.0;
const CRAWL: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFeel {
    pub turn_rate: f32,
    pub invert_pitch: bool,
    pub boost: f32,
    pub crawl: f32,
    pub zoom_to_pointer: bool,
    pub field_of_view: f32,
    /// The near clip plane, metres.
    pub near: f32,
    pub far: Option<f32>,
}

const NEAR_CLIP: f32 = 0.001;

impl Default for CameraFeel {
    fn default() -> Self {
        Self {
            turn_rate: 1.0,
            invert_pitch: false,
            boost: BOOST,
            crawl: CRAWL,
            zoom_to_pointer: true,
            field_of_view: EDITOR_FOV_Y.to_degrees(),
            near: NEAR_CLIP,
            far: None,
        }
    }
}

impl CameraFeel {
    pub fn sane(self) -> Self {
        let near = if self.near.is_finite() {
            self.near.clamp(NEAR_CLIP, 10.0)
        } else {
            NEAR_CLIP
        };
        Self {
            turn_rate: self.turn_rate.clamp(0.1, 8.0),
            boost: self.boost.clamp(1.0, 64.0),
            crawl: self.crawl.clamp(0.01, 1.0),
            field_of_view: if self.field_of_view.is_finite() {
                self.field_of_view.clamp(30.0, 100.0)
            } else {
                EDITOR_FOV_Y.to_degrees()
            },
            near,
            far: self
                .far
                .filter(|far| far.is_finite())
                .map(|far| far.clamp(near * 2.0 + 1.0, 100_000.0)),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditorViewPreset {
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
}

impl EditorViewPreset {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "Front" => Some(Self::Front),
            "Back" => Some(Self::Back),
            "Right" => Some(Self::Right),
            "Left" => Some(Self::Left),
            "Top" => Some(Self::Top),
            "Bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    fn angles(self) -> (f32, f32) {
        match self {
            Self::Front => (0.0, 0.0),
            Self::Back => (std::f32::consts::PI, 0.0),
            Self::Right => (std::f32::consts::FRAC_PI_2, 0.0),
            Self::Left => (-std::f32::consts::FRAC_PI_2, 0.0),
            Self::Top => (0.0, MAX_PITCH),
            Self::Bottom => (0.0, -MAX_PITCH),
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Front => Self::Back,
            Self::Back => Self::Front,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FlyKeys {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
}

impl FlyKeys {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn any(self) -> bool {
        self.forward || self.back || self.left || self.right || self.up || self.down
    }

    fn vector(self) -> Vec3 {
        Vec3::new(
            f32::from(self.right) - f32::from(self.left),
            f32::from(self.up) - f32::from(self.down),
            f32::from(self.forward) - f32::from(self.back),
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlyDirection {
    Forward,
    Back,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    focus: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
}

impl Glide {
    fn offset(&self) -> Vec3 {
        let level = self.pitch.cos();
        let back = Vec3::new(
            self.yaw.sin() * level,
            self.pitch.sin(),
            self.yaw.cos() * level,
        );
        back * self.distance
    }

    fn risen(self, buries: impl Fn(Vec3) -> bool) -> Self {
        [self.pitch, 0.3, 0.6, 0.9, 1.2, 1.5]
            .into_iter()
            .filter(|pitch| *pitch >= self.pitch)
            .map(|pitch| Self { pitch, ..self })
            .find(|at| !buries(at.focus + at.offset()))
            .unwrap_or(Self { pitch: 1.5, ..self })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EditorCamera {
    focus: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
    orthographic: bool,
    size: (u32, u32),
    fly_speed: f32,
    keys: FlyKeys,
    boost: bool,
    crawl: bool,
    feel: CameraFeel,
    field_of_view_override: Option<f32>,
    velocity: Vec3,
    glide: Option<Glide>,
    glide_from: Glide,
    glide_elapsed: f32,
    pub(crate) placed: bool,
}

impl Default for EditorCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorCamera {
    pub fn new() -> Self {
        Self {
            focus: Vec3::ZERO,
            yaw: std::f32::consts::FRAC_PI_4,
            pitch: 0.48,
            distance: 32.0,
            orthographic: false,
            size: (1, 1),
            fly_speed: DEFAULT_FLY_SPEED,
            keys: FlyKeys::default(),
            boost: false,
            crawl: false,
            feel: CameraFeel::default(),
            field_of_view_override: None,
            velocity: Vec3::ZERO,
            glide: None,
            glide_from: Glide {
                focus: Vec3::ZERO,
                distance: 32.0,
                yaw: std::f32::consts::FRAC_PI_4,
                pitch: 0.48,
            },
            glide_elapsed: 0.0,
            placed: false,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
    }

    pub fn focus(&self) -> Vec3 {
        self.focus
    }

    pub fn distance(&self) -> f32 {
        self.distance
    }

    pub fn orthographic(&self) -> bool {
        self.orthographic
    }

    pub fn set_orthographic(&mut self, orthographic: bool) {
        self.orthographic = orthographic;
    }

    pub fn feel(&self) -> CameraFeel {
        self.feel
    }

    pub fn set_feel(&mut self, feel: CameraFeel) {
        self.feel = feel.sane();
    }

    pub fn fly_speed(&self) -> f32 {
        self.fly_speed
    }

    pub fn set_fly_speed(&mut self, speed: f32) {
        self.fly_speed = speed.clamp(MIN_FLY_SPEED, MAX_FLY_SPEED);
    }

    pub fn nudge_fly_speed(&mut self, notches: f32) {
        if !notches.is_finite() || notches == 0.0 {
            return;
        }
        self.set_fly_speed(self.fly_speed * SPEED_STEP.powf(notches));
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_moving(&self) -> bool {
        self.keys.any() || self.glide.is_some() || self.velocity.length_squared() > 0.0
    }

    pub fn set_fly_key(&mut self, direction: FlyDirection, pressed: bool) {
        let slot = match direction {
            FlyDirection::Forward => &mut self.keys.forward,
            FlyDirection::Back => &mut self.keys.back,
            FlyDirection::Left => &mut self.keys.left,
            FlyDirection::Right => &mut self.keys.right,
            FlyDirection::Up => &mut self.keys.up,
            FlyDirection::Down => &mut self.keys.down,
        };
        *slot = pressed;
    }

    pub fn release_fly_keys(&mut self) {
        self.keys = FlyKeys::default();
        self.boost = false;
        self.crawl = false;
    }

    pub fn set_boost(&mut self, boost: bool) {
        self.boost = boost;
    }

    pub fn set_crawl(&mut self, crawl: bool) {
        self.crawl = crawl;
    }

    pub fn speed_multiplier(&self) -> f32 {
        if self.crawl {
            self.feel.crawl
        } else if self.boost {
            self.feel.boost
        } else {
            1.0
        }
    }

    fn turn(&self, delta_x: f32, delta_y: f32) -> (f32, f32) {
        let rate = TURN_PER_PIXEL * self.feel.turn_rate;
        let vertical = if self.feel.invert_pitch {
            -delta_y
        } else {
            delta_y
        };
        (delta_x * rate, vertical * rate)
    }

    pub fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        let (yaw, pitch) = self.turn(delta_x, delta_y);
        self.glide = None;
        self.yaw = (self.yaw - yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    pub fn look(&mut self, delta_x: f32, delta_y: f32) {
        let eye = self.eye();
        let (yaw, pitch) = self.turn(delta_x, delta_y);
        self.glide = None;
        self.yaw = (self.yaw - yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + pitch).clamp(-MAX_PITCH, MAX_PITCH);
        self.focus = eye - self.offset();
    }

    pub fn pan(&mut self, delta_x: f32, delta_y: f32) {
        self.glide = None;
        let (right, up, _) = self.basis();
        let world_per_pixel = self.world_per_pixel();
        self.focus += (-right * delta_x + up * delta_y) * world_per_pixel;
    }

    fn world_per_pixel(&self) -> f32 {
        2.0 * self.distance * (self.field_of_view() * 0.5).tan() / self.size.1 as f32
    }

    pub fn zoom(&mut self, wheel_delta: f32) {
        self.glide = None;
        self.distance = (self.distance * (wheel_delta * 0.0015).exp())
            .clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
    }

    pub fn zoom_towards(&mut self, wheel_delta: f32, anchor: Vec3) {
        let before = self.distance;
        let eye = self.eye();
        self.zoom(wheel_delta);
        if !anchor.is_finite() {
            return;
        }
        if !self.orthographic && self.distance < before {
            let (_, _, forward) = self.basis();
            let depth = (anchor - eye).dot(forward);
            if depth >= self.feel.near {
                let minimum = before * (1.1 * self.feel.near / depth).min(1.0);
                self.distance = self.distance.max(minimum);
            }
        }
        if self.distance != before {
            let ratio = self.distance / before;
            self.focus = anchor + (self.focus - anchor) * ratio;
        }
    }

    fn glide_to(&mut self, target: Glide) {
        self.glide_from = Glide {
            focus: self.focus,
            distance: self.distance,
            yaw: self.yaw,
            pitch: self.pitch,
        };
        self.glide_elapsed = 0.0;
        self.glide = Some(target);
    }

    pub fn frame_sphere(&mut self, center: Vec3, radius: f32) {
        let radius = radius.max(0.1);
        let distance = (radius / (self.field_of_view() * 0.5).tan() * 1.35)
            .clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
        if !self.placed {
            self.focus = center;
            self.distance = distance;
            self.placed = true;
            self.glide = None;
            return;
        }
        self.glide_to(Glide {
            focus: center,
            distance,
            yaw: self.yaw,
            pitch: self.pitch,
        });
    }

    fn at(&self) -> Glide {
        Glide {
            focus: self.focus,
            distance: self.distance,
            yaw: self.yaw,
            pitch: self.pitch,
        }
    }

    pub fn rise(&mut self, buries: impl Fn(Vec3) -> bool) {
        let aim = self.glide.unwrap_or(self.at()).risen(buries);
        match &mut self.glide {
            Some(glide) => *glide = aim,
            None => self.pitch = aim.pitch,
        }
    }

    pub fn frame_spot(&mut self, spot: Vec3) {
        const DISTANCE: f32 = 60.0;
        self.glide_to(Glide {
            focus: spot,
            distance: DISTANCE,
            yaw: self.yaw,
            pitch: LAND_PITCH,
        });
        self.placed = true;
    }

    pub fn frame_land(&mut self, places: &[Vec3], focus: Vec3, sides: [f32; 2]) {
        const ROOM: f32 = 1.06;
        let level = LAND_PITCH.cos();
        let back = Vec3::new(
            self.yaw.sin() * level,
            LAND_PITCH.sin(),
            self.yaw.cos() * level,
        );
        let right = Vec3::Y.cross(back).normalize();
        let up = back.cross(right);
        let tall = (self.field_of_view() * 0.5).tan();
        let wide = tall * self.size.0 as f32 / self.size.1.max(1) as f32;
        let fit = |axis: Vec3, [low, high]: [f32; 2]| {
            let ends = places.iter().map(|place| {
                let at = *place - focus;
                (at.dot(axis), at.dot(back))
            });
            let least = ends.clone().map(|(along, near)| along + near * low);
            let most = ends.map(|(along, near)| along + near * high);
            let (least, most) = (
                least.fold(f32::MAX, f32::min),
                most.fold(f32::MIN, f32::max),
            );
            let along = move |far: f32| (least + most - (low + high) * far) * 0.5;
            ((most - least) / (high - low), along)
        };
        let (broad, aside) = fit(right, sides.map(|side| wide * (side * 2.0 - 1.0)));
        let (high, above) = fit(up, [-tall, tall]);
        let far = (broad.max(high) * ROOM).max(0.1);
        let eye = focus + right * aside(far) + up * above(far) + back * far;
        let distance = (eye.y - focus.y).max(0.1) / back.y;
        self.glide_to(Glide {
            focus: eye - back * distance,
            distance: distance.clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE),
            yaw: self.yaw,
            pitch: LAND_PITCH,
        });
        self.placed = true;
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn place(&mut self, focus: Vec3, distance: f32, yaw: f32, pitch: f32) {
        self.focus = focus;
        self.distance = distance.clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
        self.yaw = yaw.rem_euclid(std::f32::consts::TAU);
        self.pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
        self.glide = None;
        self.placed = true;
    }

    pub fn look_at(&mut self, eye: Vec3, focus: Vec3, now: bool) {
        let offset = eye - focus;
        let distance = offset.length();
        if !distance.is_finite() || distance < 1e-4 || !focus.is_finite() {
            return;
        }
        let pitch = (offset.y / distance).clamp(-1.0, 1.0).asin();
        let yaw = offset.x.atan2(offset.z);
        let distance = distance.clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
        let pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
        if now || !self.placed {
            self.focus = focus;
            self.distance = distance;
            self.yaw = yaw.rem_euclid(std::f32::consts::TAU);
            self.pitch = pitch;
            self.glide = None;
        } else {
            self.glide_to(Glide {
                focus,
                distance,
                yaw: self.yaw + shortest_turn(self.yaw, yaw),
                pitch,
            });
        }
        self.placed = true;
    }

    pub fn field_of_view(&self) -> f32 {
        self.field_of_view_override
            .unwrap_or(self.feel.field_of_view)
            .to_radians()
    }

    pub fn set_field_of_view_override(&mut self, degrees: Option<f32>) {
        self.field_of_view_override = degrees;
    }

    pub fn set_view_preset(&mut self, preset: EditorViewPreset) {
        let (yaw, pitch) = preset.angles();
        let yaw = self.yaw + shortest_turn(self.yaw, yaw);
        self.glide_to(Glide {
            focus: self.focus,
            distance: self.distance,
            yaw,
            pitch,
        });
        self.placed = true;
    }

    pub fn current_preset(&self) -> Option<EditorViewPreset> {
        const SLACK: f32 = 0.02;
        [
            EditorViewPreset::Front,
            EditorViewPreset::Back,
            EditorViewPreset::Right,
            EditorViewPreset::Left,
            EditorViewPreset::Top,
            EditorViewPreset::Bottom,
        ]
        .into_iter()
        .find(|preset| {
            let (yaw, pitch) = preset.angles();
            let target = self
                .glide
                .map_or((self.yaw, self.pitch), |glide| (glide.yaw, glide.pitch));
            shortest_turn(target.0, yaw).abs() < SLACK && (target.1 - pitch).abs() < SLACK
        })
    }

    pub fn advance(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return false;
        }
        let mut moved = false;
        if let Some(glide) = self.glide {
            self.glide_elapsed += dt;
            let t = (self.glide_elapsed / GLIDE_TIME).min(1.0);
            let weight = asterune_game_core::world::camera_blend_weight(
                asterune_game_core::world::CAMERA_BLEND_EASE_IN_OUT,
                t,
            );
            let from = self.glide_from;
            self.focus = from.focus.lerp(glide.focus, weight);
            self.distance = from.distance + (glide.distance - from.distance) * weight;
            self.yaw = from.yaw + shortest_turn(from.yaw, glide.yaw) * weight;
            self.pitch = from.pitch + (glide.pitch - from.pitch) * weight;
            moved = true;
            if t >= 1.0 {
                self.focus = glide.focus;
                self.distance = glide.distance;
                self.yaw = glide.yaw.rem_euclid(std::f32::consts::TAU);
                self.pitch = glide.pitch;
                self.glide = None;
            }
        }

        let (right, _, forward) = self.basis();
        let wish = self.keys.vector();
        let target = if wish == Vec3::ZERO {
            Vec3::ZERO
        } else {
            let direction =
                (right * wish.x + Vec3::Y * wish.y + forward * wish.z).normalize_or_zero();
            direction * self.fly_speed * self.speed_multiplier()
        };
        let blend = 1.0 - (-dt * FLY_RESPONSE).exp();
        self.velocity += (target - self.velocity) * blend;
        if self.velocity.length_squared() > FLY_REST * FLY_REST {
            self.focus += self.velocity * dt;
            self.glide = None;
            self.placed = true;
            moved = true;
        } else if self.velocity != Vec3::ZERO {
            self.velocity = Vec3::ZERO;
            moved = true;
        }
        moved
    }

    fn offset(&self) -> Vec3 {
        self.at().offset()
    }

    pub fn eye(&self) -> Vec3 {
        self.focus + self.offset()
    }

    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let forward = (-self.offset()).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward).normalize_or(Vec3::Y);
        (right, up, forward)
    }

    pub fn matrices(&self) -> (Vec3, Mat4) {
        let eye = self.eye();
        let (_, _, forward) = self.basis();
        (
            eye,
            self.projection() * glam::camera::rh::view::look_to_mat4(eye, forward, Vec3::Y),
        )
    }

    pub fn sky_view_proj(&self) -> Mat4 {
        let (_, _, forward) = self.basis();
        self.projection() * glam::camera::rh::view::look_to_mat4(Vec3::ZERO, forward, Vec3::Y)
    }

    fn projection(&self) -> Mat4 {
        let aspect = (self.size.0 as f32 / self.size.1 as f32).max(0.1);
        if self.orthographic {
            let half_height = self.distance * (self.field_of_view() * 0.5).tan();
            let half_width = half_height * aspect;
            render::orthographic_reverse_z(
                -half_width,
                half_width,
                -half_height,
                half_height,
                -MAX_CAMERA_DISTANCE,
                MAX_CAMERA_DISTANCE,
            )
        } else {
            render::perspective_infinite_reverse_z(self.field_of_view(), aspect, self.feel.near)
        }
    }

    pub fn world_to_screen(&self, position: Vec3) -> Option<[f32; 2]> {
        let (_, view_projection) = self.matrices();
        let clip = view_projection * position.extend(1.0);
        if clip.w <= 0.0001 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if !ndc.is_finite() {
            return None;
        }
        Some([
            (ndc.x * 0.5 + 0.5) * self.size.0 as f32,
            (0.5 - ndc.y * 0.5) * self.size.1 as f32,
        ])
    }

    pub fn screen_ray(&self, x: f32, y: f32) -> Option<(Vec3, Vec3)> {
        let (width, height) = self.size;
        if width == 0 || height == 0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let (eye, view_projection) = self.matrices();
        let ndc_x = x / width as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - y / height as f32 * 2.0;
        let inverse = view_projection.inverse();
        if !inverse.is_finite() {
            return None;
        }
        let near = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
        let direction =
            render::unproject_ray(inverse, glam::Vec2::new(ndc_x, ndc_y)).normalize_or_zero();
        if direction.length_squared() < 0.5 {
            return None;
        }
        Some((if self.orthographic { near } else { eye }, direction))
    }

    pub fn focus_plane_point(&self, x: f32, y: f32) -> Option<Vec3> {
        let (origin, direction) = self.screen_ray(x, y)?;
        let (_, _, forward) = self.basis();
        let denominator = direction.dot(forward);
        if denominator.abs() < 1e-6 {
            return None;
        }
        let t = (self.focus - origin).dot(forward) / denominator;
        (t.is_finite() && t > 0.0).then(|| origin + direction * t)
    }
}

fn shortest_turn(from: f32, to: f32) -> f32 {
    let mut delta = (to - from) % std::f32::consts::TAU;
    if delta > std::f32::consts::PI {
        delta -= std::f32::consts::TAU;
    } else if delta < -std::f32::consts::PI {
        delta += std::f32::consts::TAU;
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> EditorCamera {
        let mut camera = EditorCamera::new();
        camera.set_size(1600, 900);
        camera
    }

    #[test]
    fn look_fixes_eye_orbit_fixes_focus() {
        let mut camera = fresh();
        let eye = camera.eye();
        camera.look(120.0, 40.0);
        assert!(camera.eye().distance(eye) < 1e-3, "a look moved the eye");
        assert!(
            camera.focus().distance(Vec3::ZERO) > 1.0,
            "a look did not turn"
        );

        let mut camera = fresh();
        camera.orbit(120.0, 40.0);
        assert_eq!(camera.focus(), Vec3::ZERO, "an orbit moved the pivot");
        assert!(camera.eye().distance(eye) > 1.0, "an orbit did not swing");
    }

    #[test]
    fn view_presets_match_named_directions() {
        for (preset, side) in [
            (EditorViewPreset::Right, Vec3::X),
            (EditorViewPreset::Left, Vec3::NEG_X),
            (EditorViewPreset::Top, Vec3::Y),
            (EditorViewPreset::Bottom, Vec3::NEG_Y),
            (EditorViewPreset::Front, Vec3::Z),
            (EditorViewPreset::Back, Vec3::NEG_Z),
        ] {
            let mut camera = fresh();
            camera.set_view_preset(preset);
            for _ in 0..600 {
                camera.advance(1.0 / 60.0);
            }
            let from = (camera.eye() - camera.focus()).normalize();
            assert!(from.dot(side) > 0.99, "{preset:?} looks from {from:?}");
        }
    }

    #[test]
    fn pitch_clamped_below_pole() {
        let mut camera = fresh();
        camera.orbit(0.0, 100_000.0);
        assert!(camera.pitch < MAX_PITCH + 1e-4 && camera.pitch > MAX_PITCH - 1e-4);
        let (right, up, forward) = camera.basis();
        assert!(right.length() > 0.99 && up.length() > 0.99 && forward.length() > 0.99);
    }

    #[test]
    fn fly_forward_matches_speed() {
        let mut camera = fresh();
        camera.set_fly_speed(10.0);
        camera.set_fly_key(FlyDirection::Forward, true);
        let (_, _, forward) = camera.basis();
        let start = camera.focus();
        for _ in 0..600 {
            camera.advance(1.0 / 60.0);
        }
        let travelled = camera.focus() - start;
        assert!(travelled.normalize().dot(forward) > 0.999, "{travelled:?}");
        assert!(
            travelled.length() > 95.0 && travelled.length() < 100.5,
            "{travelled:?}"
        );
    }

    #[test]
    fn opposed_fly_keys_cancel() {
        let mut camera = fresh();
        camera.set_fly_key(FlyDirection::Forward, true);
        camera.set_fly_key(FlyDirection::Back, true);
        let start = camera.focus();
        for _ in 0..60 {
            camera.advance(1.0 / 60.0);
        }
        assert_eq!(camera.focus(), start, "opposed keys moved the camera");

        camera.set_fly_key(FlyDirection::Back, false);
        for _ in 0..60 {
            camera.advance(1.0 / 60.0);
        }
        assert!(camera.focus() != start);
        camera.release_fly_keys();
        for _ in 0..120 {
            camera.advance(1.0 / 60.0);
        }
        let resting = camera.focus();
        for _ in 0..120 {
            camera.advance(1.0 / 60.0);
        }
        assert_eq!(camera.focus(), resting, "the camera never came to rest");
        assert!(!camera.is_moving());
    }

    #[test]
    fn flight_is_frame_rate_independent() {
        let mut fast = fresh();
        let mut slow = fresh();
        for camera in [&mut fast, &mut slow] {
            camera.set_fly_speed(20.0);
            camera.set_fly_key(FlyDirection::Forward, true);
        }
        for _ in 0..480 {
            fast.advance(1.0 / 240.0);
        }
        for _ in 0..60 {
            slow.advance(1.0 / 30.0);
        }
        let difference = fast.focus().distance(slow.focus());
        assert!(difference < 0.5, "{difference} m apart");
    }

    #[test]
    fn boost_and_crawl_scale_speed() {
        let mut camera = fresh();
        camera.set_fly_speed(10.0);
        assert_eq!(camera.speed_multiplier(), 1.0);
        camera.set_boost(true);
        assert!(camera.speed_multiplier() > 1.0);
        camera.set_crawl(true);
        assert!(
            camera.speed_multiplier() < 1.0,
            "crawl did not win over boost"
        );
        camera.set_boost(false);
        camera.set_crawl(false);
        assert_eq!(camera.speed_multiplier(), 1.0);
    }

    #[test]
    fn fly_speed_steps_and_clamps() {
        let mut camera = fresh();
        camera.set_fly_speed(10.0);
        camera.nudge_fly_speed(1.0);
        assert!((camera.fly_speed() - 12.5).abs() < 1e-4);
        camera.nudge_fly_speed(-1.0);
        assert!((camera.fly_speed() - 10.0).abs() < 1e-3);
        camera.nudge_fly_speed(-1000.0);
        assert_eq!(camera.fly_speed(), MIN_FLY_SPEED);
        camera.nudge_fly_speed(1000.0);
        assert_eq!(camera.fly_speed(), MAX_FLY_SPEED);
    }

    #[test]
    fn zoom_reaches_centimetre_details() {
        let mut camera = fresh();
        camera.place(Vec3::ZERO, 1.0, 0.0, 0.0);
        camera.zoom(-4000.0);
        assert!((camera.eye().z - 0.01).abs() < 1e-6);
    }

    #[test]
    fn pointer_zoom_keeps_close_surface_in_view() {
        let mut camera = fresh();
        camera.place(Vec3::ZERO, 1.0, 0.0, 0.0);
        let anchor = Vec3::new(0.004, 0.0, 0.98);
        let pixel = camera.world_to_screen(anchor).unwrap();
        for _ in 0..40 {
            camera.zoom_towards(-120.0, anchor);
        }
        let (_, projection) = camera.matrices();
        let clip = projection * anchor.extend(1.0);
        assert!(clip.w < 0.005 && clip.w > clip.z, "{clip:?}");
        let after = camera.world_to_screen(anchor).unwrap();
        assert!((after[0] - pixel[0]).abs() < 0.5, "{pixel:?} -> {after:?}");
    }

    #[test]
    fn zoom_to_point_fixed() {
        let mut camera = fresh();
        camera.place(Vec3::ZERO, 40.0, 0.7, 0.4);
        let pixel = [1100.0_f32, 300.0_f32];
        let anchor = camera.focus_plane_point(pixel[0], pixel[1]).unwrap();
        for _ in 0..8 {
            camera.zoom_towards(-120.0, anchor);
            let after = camera.world_to_screen(anchor).unwrap();
            assert!((after[0] - pixel[0]).abs() < 0.5, "{after:?}");
            assert!((after[1] - pixel[1]).abs() < 0.5, "{after:?}");
        }
        assert!(camera.distance() < 40.0, "zooming in did not approach");
    }

    #[test]
    fn view_preset_uses_shortest_rotation() {
        let mut camera = fresh();
        camera.place(
            Vec3::ZERO,
            30.0,
            (-0.15_f32).rem_euclid(std::f32::consts::TAU),
            0.0,
        );
        camera.set_view_preset(EditorViewPreset::Front);
        for _ in 0..240 {
            camera.advance(1.0 / 60.0);
            assert!(shortest_turn(camera.yaw, 0.0).abs() <= 0.1501);
        }
        assert_eq!(camera.current_preset(), Some(EditorViewPreset::Front));
        assert!(camera.glide.is_none(), "the glide never landed");
    }

    #[test]
    fn gesture_interrupts_glide() {
        let mut camera = fresh();
        camera.placed = true;
        camera.frame_sphere(Vec3::new(100.0, 0.0, 0.0), 4.0);
        camera.advance(1.0 / 60.0);
        assert!(camera.focus().x > 0.0 && camera.focus().x < 100.0);
        camera.orbit(10.0, 0.0);
        let held = camera.focus();
        for _ in 0..60 {
            camera.advance(1.0 / 60.0);
        }
        assert_eq!(camera.focus(), held, "the glide outlived the gesture");
    }

    #[test]
    fn camera_glide_uses_brain_blend() {
        let mut camera = fresh();
        camera.place(Vec3::ZERO, 20.0, 0.0, 0.3);
        camera.look_at(
            Vec3::new(100.0, 0.0, 20.0),
            Vec3::new(100.0, 0.0, 0.0),
            false,
        );
        let steps = 40;
        let dt = GLIDE_TIME / steps as f32;
        for _ in 0..steps / 2 {
            camera.advance(dt);
        }
        let weight = asterune_game_core::world::camera_blend_weight(
            asterune_game_core::world::CAMERA_BLEND_EASE_IN_OUT,
            0.5,
        );
        assert!(
            (camera.focus().x - 100.0 * weight).abs() < 0.5,
            "half way at half time: {}",
            camera.focus()
        );
        for _ in 0..steps / 2 + 1 {
            camera.advance(dt);
        }
        assert!(camera.glide.is_none(), "landed");
        assert_eq!(camera.focus(), Vec3::new(100.0, 0.0, 0.0));
    }

    #[test]
    fn terrain_framing_keeps_target_visible() {
        let cases = [
            ((1600, 700), [0.0, 1.0]),
            ((700, 900), [0.0, 1.0]),
            ((812, 360), [0.27, 1.0]),
            ((1000, 700), [0.0, 0.5]),
        ];
        for (size, sides) in cases {
            let mut camera = fresh();
            camera.set_size(size.0, size.1);
            let (low, high) = (
                Vec3::new(-250.0, -20.0, -250.0),
                Vec3::new(260.0, 90.0, 250.0),
            );
            let corners = [low.x, high.x]
                .map(|x| [low.y, high.y].map(|y| [low.z, high.z].map(|z| Vec3::new(x, y, z))));
            let corners = corners.as_flattened().as_flattened();
            camera.frame_land(corners, Vec3::new(5.0, 12.0, 0.0), sides);
            for _ in 0..240 {
                camera.advance(1.0 / 60.0);
            }
            let (wide, tall) = (size.0 as f32, size.1 as f32);
            let mut span = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
            for x in [low.x, high.x] {
                for y in [low.y, high.y] {
                    for z in [low.z, high.z] {
                        let at = camera.world_to_screen(Vec3::new(x, y, z)).unwrap();
                        span[0] = span[0].min(at[0] / wide);
                        span[1] = span[1].max(at[0] / wide);
                        span[2] = span[2].min(at[1] / tall);
                        span[3] = span[3].max(at[1] / tall);
                    }
                }
            }
            let [left, right] = sides;
            assert!(span[0] >= left && span[1] <= right, "{size:?}: {span:?}");
            assert!(span[2] >= 0.0 && span[3] <= 1.0, "{size:?}: {span:?}");
            let filled = ((span[1] - span[0]) / (right - left)).max(span[3] - span[2]);
            assert!(filled > 0.85, "{size:?}: {span:?}");
        }
    }

    #[test]
    fn unplaced_camera_frames_immediately() {
        let mut camera = fresh();
        assert!(!camera.placed);
        camera.frame_sphere(Vec3::new(10.0, 2.0, -3.0), 2.0);
        assert_eq!(camera.focus(), Vec3::new(10.0, 2.0, -3.0));
        assert!(camera.placed);
    }

    #[test]
    fn orthographic_toggle_preserves_scale() {
        let mut camera = fresh();
        camera.place(Vec3::ZERO, 40.0, 0.0, 0.0);
        let sample = Vec3::new(6.0, 3.0, 0.0);
        let perspective = camera.world_to_screen(sample).unwrap();
        camera.set_orthographic(true);
        let orthographic = camera.world_to_screen(sample).unwrap();
        assert!(
            (perspective[0] - orthographic[0]).abs() < 0.5,
            "{perspective:?} {orthographic:?}"
        );
        assert!(
            (perspective[1] - orthographic[1]).abs() < 0.5,
            "{perspective:?} {orthographic:?}"
        );
    }

    #[test]
    fn orthographic_ray_starts_at_pixel() {
        let mut camera = fresh();
        camera.place(Vec3::ZERO, 40.0, 0.0, 0.0);
        camera.set_orthographic(true);
        let (left, left_direction) = camera.screen_ray(200.0, 450.0).unwrap();
        let (right, right_direction) = camera.screen_ray(1400.0, 450.0).unwrap();
        assert!(left.distance(right) > 1.0, "parallel rays shared an origin");
        assert!(
            left_direction.dot(right_direction) > 0.9999,
            "rays were not parallel"
        );
    }

    #[test]
    fn focus_plane_centre_is_focus() {
        let mut camera = fresh();
        camera.place(Vec3::new(1.0, 2.0, 3.0), 25.0, 0.9, 0.3);
        let point = camera.focus_plane_point(800.0, 450.0).unwrap();
        assert!(point.distance(camera.focus()) < 1e-2, "{point:?}");
    }
}
