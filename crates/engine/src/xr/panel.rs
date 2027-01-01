use glam::{Quat, Vec2, Vec3};

use super::XrPose;

pub const DISTANCE: f32 = 0.85;
pub const WIDTH: f32 = 1.05;
pub const DROP: f32 = 0.12;
const FOLLOW_ANGLE: f32 = 50.0 * std::f32::consts::PI / 180.0;
/// How long the head must stay turned before it does.
const FOLLOW_DELAY: f32 = 0.6;
const FOLLOW_RATE: f32 = 6.0;
pub const RADIUS: f32 = DISTANCE;

#[derive(Clone, Copy, Debug)]
pub struct GuiPanel {
    pub pose: XrPose,
    pub size: Vec2,
    pub radius: f32,
    target: Option<XrPose>,
    turned_for: f32,
    placed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelHit {
    pub distance: f32,
    pub uv: Vec2,
}

impl GuiPanel {
    pub fn new(aspect: f32) -> Self {
        Self {
            pose: XrPose::IDENTITY,
            size: Vec2::new(WIDTH, WIDTH / aspect.max(0.1)),
            radius: RADIUS,
            target: None,
            turned_for: 0.0,
            placed: false,
        }
    }

    pub fn is_placed(&self) -> bool {
        self.placed
    }

    pub fn place_for(head: XrPose) -> XrPose {
        let yaw = super::heading(head.orientation);
        let facing = Quat::from_rotation_y(yaw);
        XrPose {
            position: head.position + facing * Vec3::new(0.0, -DROP, -DISTANCE),
            orientation: facing,
        }
    }

    pub fn snap_to(&mut self, head: XrPose) {
        self.pose = Self::place_for(head);
        self.target = None;
        self.turned_for = 0.0;
        self.placed = true;
    }

    pub fn follow(&mut self, head: XrPose, dt: f32) {
        if !self.placed {
            self.snap_to(head);
            return;
        }
        let to_panel = self.pose.position - head.position;
        let flat = Vec2::new(to_panel.x, to_panel.z);
        let forward = head.orientation * -Vec3::Z;
        let look = Vec2::new(forward.x, forward.z);
        let away = if flat.length_squared() < 1e-6 || look.length_squared() < 1e-6 {
            0.0
        } else {
            flat.normalize()
                .dot(look.normalize())
                .clamp(-1.0, 1.0)
                .acos()
        };
        let too_far = flat.length() > DISTANCE * 2.0 || flat.length() < DISTANCE * 0.4;
        if away > FOLLOW_ANGLE || too_far {
            self.turned_for += dt;
        } else {
            self.turned_for = 0.0;
        }
        if self.turned_for >= FOLLOW_DELAY || (too_far && self.turned_for > 0.0) {
            self.target = Some(Self::place_for(head));
            self.turned_for = 0.0;
        }
        if let Some(target) = self.target {
            let blend = 1.0 - (-FOLLOW_RATE * dt.max(0.0)).exp();
            self.pose.position = self.pose.position.lerp(target.position, blend);
            self.pose.orientation = self.pose.orientation.slerp(target.orientation, blend);
            if self.pose.position.distance(target.position) < 0.005 {
                self.pose = target;
                self.target = None;
            }
        }
    }

    pub fn hit(&self, origin: Vec3, direction: Vec3) -> Option<PanelHit> {
        let inverse = self.pose.orientation.inverse();
        let local_origin = inverse * (origin - self.pose.position);
        let local_direction = (inverse * direction).normalize_or_zero();
        surface_hit(self.size, self.radius, local_origin, local_direction)
    }
}

pub fn surface_hit(size: Vec2, radius: f32, origin: Vec3, direction: Vec3) -> Option<PanelHit> {
    let on_panel = |point: Vec3, distance: f32, across: f32| {
        let uv = Vec2::new(across / size.x + 0.5, 0.5 - point.y / size.y);
        ((0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y))
            .then_some(PanelHit { distance, uv })
    };
    if radius <= 0.0 {
        if direction.z > -1e-4 {
            return None;
        }
        let distance = -origin.z / direction.z;
        if distance < 0.0 {
            return None;
        }
        let point = origin + direction * distance;
        return on_panel(point, distance, point.x);
    }
    let (x, z) = (origin.x, origin.z - radius);
    let (dx, dz) = (direction.x, direction.z);
    let a = dx * dx + dz * dz;
    if a < 1e-8 {
        return None;
    }
    let b = 2.0 * (x * dx + z * dz);
    let c = x * x + z * z - radius * radius;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    for distance in [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)] {
        if distance < 0.0 {
            continue;
        }
        let point = origin + direction * distance;
        let offset = Vec2::new(point.x, point.z - radius);
        let angle = offset.x.atan2(-offset.y);
        let inward = -Vec2::new(offset.x, offset.y) / radius;
        if Vec2::new(dx, dz).dot(inward) > 0.0 {
            continue;
        }
        if let Some(hit) = on_panel(point, distance, angle * radius) {
            return Some(hit);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head_at(yaw: f32) -> XrPose {
        XrPose {
            position: Vec3::new(0.0, 1.6, 0.0),
            orientation: Quat::from_rotation_y(yaw),
        }
    }

    #[test]
    fn panel_appears_in_front_of_head() {
        let mut panel = GuiPanel::new(1.6);
        panel.follow(head_at(0.0), 0.0);
        assert!((panel.pose.position - Vec3::new(0.0, 1.6 - DROP, -DISTANCE)).length() < 1e-5);
        let hit = panel
            .hit(Vec3::new(0.0, 1.6 - DROP, 0.0), -Vec3::Z)
            .expect("straight ahead hits the middle");
        assert!((hit.distance - DISTANCE).abs() < 1e-5);
        assert!((hit.uv - Vec2::splat(0.5)).length() < 1e-5);
    }

    #[test]
    fn ray_maps_to_gui_with_y_down() {
        let mut panel = GuiPanel::new(1.6);
        panel.radius = 0.0;
        panel.snap_to(head_at(0.0));
        let centre = panel.pose.position;
        let top_left = centre + Vec3::new(-panel.size.x * 0.25, panel.size.y * 0.25, 0.0);
        let hit = panel
            .hit(top_left + Vec3::Z, -Vec3::Z)
            .expect("hits the upper left quarter");
        assert!((hit.uv - Vec2::splat(0.25)).length() < 1e-4, "{:?}", hit.uv);
        assert!(
            panel.hit(centre + Vec3::Z * 2.0, Vec3::Z).is_none(),
            "pointing away"
        );
        assert!(
            panel.hit(centre - Vec3::Z, Vec3::Z).is_none(),
            "the back of the panel takes no input"
        );
    }

    #[test]
    fn panel_curve_preserves_viewing_distance() {
        let mut panel = GuiPanel::new(1.6);
        panel.snap_to(head_at(0.0));
        let eye = Vec3::new(0.0, 1.6 - DROP, 0.0);
        let edge = (panel.size.x * 0.48) / panel.radius;
        let direction = Vec3::new(edge.sin(), 0.0, -edge.cos());
        let hit = panel.hit(eye, direction).expect("the edge is on the panel");
        assert!((hit.distance - RADIUS).abs() < 1e-4, "{}", hit.distance);
        assert!((hit.uv.x - 0.98).abs() < 1e-3, "{:?}", hit.uv);
        let beyond = (panel.size.x * 0.55) / panel.radius;
        assert!(
            panel
                .hit(eye, Vec3::new(beyond.sin(), 0.0, -beyond.cos()))
                .is_none()
        );
        panel.radius = 0.0;
        let hit = panel.hit(eye, -Vec3::Z).expect("flat, straight ahead");
        assert!((hit.uv - Vec2::splat(0.5)).length() < 1e-5);
    }

    #[test]
    fn panel_follows_turns_but_ignores_glances() {
        let mut panel = GuiPanel::new(1.6);
        panel.snap_to(head_at(0.0));
        let start = panel.pose.position;
        for _ in 0..20 {
            panel.follow(head_at(70f32.to_radians()), 1.0 / 90.0);
        }
        assert_eq!(panel.pose.position, start, "a short look does not move it");
        for _ in 0..400 {
            panel.follow(head_at(90f32.to_radians()), 1.0 / 90.0);
        }
        let expected = GuiPanel::place_for(head_at(90f32.to_radians()));
        assert!(
            panel.pose.position.distance(expected.position) < 0.01,
            "{} vs {}",
            panel.pose.position,
            expected.position
        );
    }
}
